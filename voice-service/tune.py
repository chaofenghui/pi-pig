"""small 模型调优：beam_size / 线程数 / VAD 对延迟与 CER 的影响。

目标：找到「延迟可接受 + CER 不劣化」的配置。
同时测常驻服务场景下的单句端到端延迟（模型只加载一次）。
"""
import os
import sys
import time
import json

os.environ.setdefault("HF_ENDPOINT", "https://hf-mirror.com")

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from bench import load_wav_16k, wav_duration, log
from ab_test import TEXTS, SETS, cer  # noqa
import re

def normalize(t):
    CN_NUM = {'零':0,'一':1,'二':2,'两':2,'三':3,'四':4,'五':5,'六':6,'七':7,'八':8,'九':9}
    CN_UNIT = {'十':10,'百':100,'千':1000,'万':10000,'亿':100000000}
    def cn2int(s):
        total, section, num = 0, 0, 0
        for ch in s:
            if ch in CN_NUM: num = CN_NUM[ch]
            elif ch in CN_UNIT:
                u = CN_UNIT[ch]
                if u >= 10000:
                    section = (section + (num or 1)) * u; total += section; section = 0
                else:
                    section += (num or 1) * u
                num = 0
        return total + section + num
    t = re.sub(r'[零一二两三四五六七八九十百千万亿]+', lambda m: str(cn2int(m.group(0))), t)
    return re.sub(r'[^\w\u4e00-\u9fff]', '', t).lower()

def edit_dist(r, h):
    d = [[0]*(len(h)+1) for _ in range(len(r)+1)]
    for i in range(len(r)+1): d[i][0] = i
    for j in range(len(h)+1): d[0][j] = j
    for i in range(1, len(r)+1):
        for j in range(1, len(h)+1):
            c = 0 if r[i-1] == h[j-1] else 1
            d[i][j] = min(d[i-1][j]+1, d[i][j-1]+1, d[i-1][j-1]+c)
    return d[len(r)][len(h)]

CONFIGS = [
    {"beam": 5, "threads": 4,  "vad": False},
    {"beam": 5, "threads": 8,  "vad": False},
    {"beam": 5, "threads": 16, "vad": False},
    {"beam": 1, "threads": 4,  "vad": False},
    {"beam": 1, "threads": 8,  "vad": False},
    {"beam": 1, "threads": 16, "vad": False},
    {"beam": 1, "threads": 8,  "vad": True},
]

def main():
    from faster_whisper import WhisperModel

    # 只用 SAPI 标准发音音频（更接近真人，排除 piper 音质干扰）
    folder, pattern = SETS["B_sapi"]
    wavs = [(os.path.join(folder, pattern.format(i)), TEXTS[i]) for i in range(len(TEXTS))]
    wavs = [(p, t) for p, t in wavs if os.path.exists(p)]
    total_audio = sum(wav_duration(p) for p, _ in wavs)
    log(f"测试音频: {len(wavs)} 段, 共 {total_audio:.2f}s")

    results = []
    for cfg in CONFIGS:
        t0 = time.perf_counter()
        model = WhisperModel("small", device="cpu", compute_type="int8",
                             cpu_threads=cfg["threads"])
        load_s = time.perf_counter() - t0

        errs = chars = 0
        infer_total = 0.0
        per_utt = []
        for path, ref in wavs:
            dur = wav_duration(path)
            audio = load_wav_16k(path)
            t0 = time.perf_counter()
            segs, _ = model.transcribe(audio, language="zh", beam_size=cfg["beam"],
                                       vad_filter=cfg["vad"],
                                       initial_prompt="以下是普通话的句子。")
            hyp = "".join(s.text for s in segs).strip()
            dt = time.perf_counter() - t0
            infer_total += dt
            r, h = normalize(ref), normalize(hyp)
            errs += edit_dist(r, h); chars += len(r)
            per_utt.append({"audio_s": round(dur, 2), "infer_s": round(dt, 3),
                            "latency_per_utt": round(dt, 3)})

        micro = errs / chars * 100
        rtf = infer_total / total_audio
        row = {**cfg, "load_s": round(load_s, 2), "micro_cer_pct": round(micro, 2),
               "err": errs, "chars": chars, "total_infer_s": round(infer_total, 3),
               "rtf": round(rtf, 4), "realtime_x": round(1/rtf, 2) if rtf > 0 else None,
               "per_utt": per_utt}
        results.append(row)
        log(f"  beam={cfg['beam']} threads={cfg['threads']:2d} vad={str(cfg['vad']):5s}"
            f" → CER={micro:5.2f}%  RTF={rtf:.4f} ({1/rtf:5.2f}x实时)"
            f"  总推理={infer_total:.2f}s  加载={load_s:.2f}s")
        del model

    # 常驻服务场景：模拟「服务已启动，来一句 5 秒的话」的端到端等待
    log("\n" + "="*70)
    log("常驻服务场景：单句延迟（不含模型加载，服务启动时已加载）")
    log("="*70)
    for r in results:
        # 取最长那句（最坏情况）和平均
        worst = max(u["infer_s"] for u in r["per_utt"])
        avg = sum(u["infer_s"] for u in r["per_utt"]) / len(r["per_utt"])
        log(f"  beam={r['beam']} th={r['threads']:2d} vad={str(r['vad']):5s}"
            f" → 平均{avg:.2f}s  最坏{worst:.2f}s  CER={r['micro_cer_pct']:.2f}%")

    out = os.path.join(HERE, "tuning_result.json")
    with open(out, "w", encoding="utf-8") as f:
        json.dump(results, f, ensure_ascii=False, indent=2)
    log(f"\n已保存: {out}")

if __name__ == "__main__":
    main()
