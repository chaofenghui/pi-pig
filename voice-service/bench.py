"""端侧语音 benchmark — 在 Ryzen 7 8845H (AVX512+VNNI) 上实测 faster-whisper + piper-tts。

产出：
  1. TTS 延迟 / RTF（合成速度 vs 音频时长）
  2. ASR 延迟 / RTF / CER（字错率）
  3. 模型加载耗时（冷启动）

用法：python bench.py [--models base,small] [--skip-tts] [--skip-asr]
"""
import argparse
import os
import sys
import time
import json
import wave
import math

# 必须走镜像，huggingface.co 在本机不可达
os.environ.setdefault("HF_ENDPOINT", "https://hf-mirror.com")

import numpy as np

RESULTS = {"host": {}, "tts": {}, "asr": {}}


def log(msg=""):
    print(msg, flush=True)


def cer(ref: str, hyp: str) -> float:
    """字错率（Character Error Rate），中文按字计算。用编辑距离。"""
    import re
    # 只保留中文字符和字母数字，去掉标点空格
    clean = lambda s: re.sub(r"[^\w\u4e00-\u9fff]", "", s).lower()
    r, h = list(clean(ref)), list(clean(hyp))
    if not r:
        return 0.0 if not h else 1.0
    d = [[0] * (len(h) + 1) for _ in range(len(r) + 1)]
    for i in range(len(r) + 1):
        d[i][0] = i
    for j in range(len(h) + 1):
        d[0][j] = j
    for i in range(1, len(r) + 1):
        for j in range(1, len(h) + 1):
            cost = 0 if r[i - 1] == h[j - 1] else 1
            d[i][j] = min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + cost)
    return d[len(r)][len(h)] / len(r)


def wav_duration(path: str) -> float:
    with wave.open(path, "rb") as w:
        return w.getnframes() / float(w.getframerate())


def load_wav_16k(path: str) -> np.ndarray:
    """自己解码 + 重采样到 16kHz float32。

    绕开 faster-whisper 内置的 av.open(..., metadata_errors=...)：
    该参数在 av 19.x 已被移除，会抛 TypeError。
    """
    with wave.open(path, "rb") as w:
        n_ch = w.getnchannels()
        sw = w.getsampwidth()
        rate = w.getframerate()
        raw = w.readframes(w.getnframes())

    if sw != 2:
        raise ValueError(f"只支持 16bit PCM，实际 sampwidth={sw}")
    pcm = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
    if n_ch > 1:
        pcm = pcm.reshape(-1, n_ch).mean(axis=1)

    if rate == 16000:
        return pcm

    # 线性插值重采样到 16kHz
    target = 16000
    n_out = int(round(len(pcm) * target / rate))
    if n_out <= 1:
        return pcm
    x_old = np.linspace(0.0, 1.0, num=len(pcm), dtype=np.float64)
    x_new = np.linspace(0.0, 1.0, num=n_out, dtype=np.float64)
    return np.interp(x_new, x_old, pcm).astype(np.float32)


def bench_tts(texts):
    """Piper TTS：合成中文语音，测延迟和 RTF。"""
    log("\n" + "=" * 62)
    log("【TTS】piper-tts  zh_CN-huayan-medium")
    log("=" * 62)
    from piper import PiperVoice

    model = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                         "models", "piper", "zh_CN-huayan-medium.onnx")
    if not os.path.exists(model):
        log("  ✗ 模型不存在: " + model)
        return None

    t0 = time.perf_counter()
    voice = PiperVoice.load(model)
    load_s = time.perf_counter() - t0
    log(f"  模型加载（冷启动）: {load_s:.2f}s")

    out_dir = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bench_out")
    os.makedirs(out_dir, exist_ok=True)

    rows = []
    for i, text in enumerate(texts):
        wav_path = os.path.join(out_dir, f"tts_{i}.wav")
        t0 = time.perf_counter()
        with wave.open(wav_path, "wb") as wf:
            voice.synthesize_wav(text, wf)
        synth_s = time.perf_counter() - t0
        dur = wav_duration(wav_path)
        rtf = synth_s / dur if dur > 0 else float("inf")
        rows.append({"text": text, "chars": len(text), "audio_s": round(dur, 2),
                     "synth_s": round(synth_s, 3), "rtf": round(rtf, 4),
                     "wav": wav_path})
        speed = f"  ({'快于实时' if rtf < 1 else '慢于实时'} {1/rtf:.1f}x)" if rtf > 0 else ""
        log(f"  [{i}] {len(text):3d}字 → 音频{dur:5.2f}s  合成{synth_s:6.3f}s  RTF={rtf:.4f}{speed}")

    # 首包延迟近似：用最短文本
    avg_rtf = sum(r["rtf"] for r in rows) / len(rows) if rows else 0
    summary = {"load_s": round(load_s, 2), "avg_rtf": round(avg_rtf, 4),
               "realtime_factor": round(1 / avg_rtf, 1) if avg_rtf > 0 else None,
               "runs": rows}
    RESULTS["tts"] = summary
    log(f"\n  → 平均 RTF {avg_rtf:.4f}（= 实时的 {1/avg_rtf:.1f} 倍速）" if avg_rtf > 0 else "")
    return summary


def bench_asr(model_names, wav_files=None, ref_texts=None):
    """faster-whisper：测加载、推理延迟、RTF、CER。"""
    log("\n" + "=" * 62)
    log("【ASR】faster-whisper  (CTranslate2, int8, CPU)")
    log("=" * 62)
    from faster_whisper import WhisperModel

    # 若没给 wav，用 TTS 产出的音频做回环测试（自带参考文本，可算 CER）
    if not wav_files:
        out_dir = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bench_out")
        wav_files = []
        for f in sorted(os.listdir(out_dir)) if os.path.isdir(out_dir) else []:
            if f.startswith("tts_") and f.endswith(".wav"):
                wav_files.append(os.path.join(out_dir, f))
        if wav_files:
            log(f"  使用 TTS 生成的 {len(wav_files)} 段音频做回环测试（可算 CER）")

    if not wav_files:
        log("  ✗ 没有可测的音频")
        return None

    per_model = {}
    for name in model_names:
        log(f"\n  --- 模型: {name} (compute_type=int8) ---")
        try:
            t0 = time.perf_counter()
            model = WhisperModel(name, device="cpu", compute_type="int8")
            load_s = time.perf_counter() - t0
            log(f"  加载/下载耗时: {load_s:.2f}s")
        except Exception as e:
            log(f"  ✗ 加载失败: {type(e).__name__}: {str(e)[:200]}")
            per_model[name] = {"error": str(e)[:300]}
            continue

        runs = []
        for i, wav in enumerate(wav_files):
            dur = wav_duration(wav)
            audio = load_wav_16k(wav)
            t0 = time.perf_counter()
            segments, info = model.transcribe(
                audio, language="zh", beam_size=5, vad_filter=False,
                initial_prompt="以下是普通话的句子。")
            text = "".join(s.text for s in segments).strip()
            infer_s = time.perf_counter() - t0
            rtf = infer_s / dur if dur > 0 else float("inf")
            ref = ref_texts[i] if ref_texts and i < len(ref_texts) else None
            e = cer(ref, text) if ref else None
            runs.append({"wav": os.path.basename(wav), "audio_s": round(dur, 2),
                         "infer_s": round(infer_s, 3), "rtf": round(rtf, 4),
                         "cer": round(e, 4) if e is not None else None,
                         "ref": ref, "hyp": text})
            cer_s = f"  CER={e*100:5.2f}%" if e is not None else ""
            log(f"  [{i}] 音频{dur:5.2f}s 推理{infer_s:6.3f}s RTF={rtf:.4f}{cer_s}")
            if ref:
                log(f"       参考: {ref}")
                log(f"       识别: {text}")

        avg_rtf = sum(r["rtf"] for r in runs) / len(runs)
        cers = [r["cer"] for r in runs if r["cer"] is not None]
        avg_cer = sum(cers) / len(cers) if cers else None
        per_model[name] = {
            "load_s": round(load_s, 2),
            "avg_rtf": round(avg_rtf, 4),
            "realtime_factor": round(1 / avg_rtf, 1) if avg_rtf > 0 else None,
            "avg_cer_pct": round(avg_cer * 100, 2) if avg_cer is not None else None,
            "runs": runs,
        }
        log(f"  → {name}: 平均RTF {avg_rtf:.4f}（实时的 {1/avg_rtf:.1f} 倍）"
            + (f"，平均CER {avg_cer*100:.2f}%" if avg_cer is not None else ""))
        del model

    RESULTS["asr"] = per_model
    return per_model


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--models", default="base,small")
    ap.add_argument("--skip-tts", action="store_true")
    ap.add_argument("--skip-asr", action="store_true")
    args = ap.parse_args()

    import platform
    RESULTS["host"] = {
        "python": platform.python_version(),
        "cpu": platform.processor(),
        "machine": platform.machine(),
        "time": time.strftime("%Y-%m-%d %H:%M:%S"),
    }
    log("=" * 62)
    log("端侧语音 Benchmark — Lenovo ThinkBook 16 G6+ / Ryzen 7 8845H")
    log("=" * 62)
    log(f"Python {platform.python_version()} | {platform.machine()}")
    log(f"HF_ENDPOINT = {os.environ.get('HF_ENDPOINT')}")

    # 测试文本：模拟和小猪的真实对话，长短搭配
    tts_texts = [
        "你好呀，我是小猪。",
        "今天天气真不错，我们一起去公园玩吧。",
        "兵马俑在陕西西安，是两千多年前秦始皇的地下军队，一共有八千多件呢。",
        "你可以右键点我，选语音输入，然后对我说话，我就能听懂啦。",
    ]

    if not args.skip_tts:
        bench_tts(tts_texts)

    if not args.skip_asr:
        names = [m.strip() for m in args.models.split(",") if m.strip()]
        # 用 TTS 文本作为参考文本算 CER（音频文件名 tts_N.wav 与 tts_texts 下标对应）
        bench_asr(names, ref_texts=tts_texts)

    out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bench_result.json")
    with open(out, "w", encoding="utf-8") as f:
        json.dump(RESULTS, f, ensure_ascii=False, indent=2)
    log(f"\n结果已保存: {out}")


if __name__ == "__main__":
    main()
