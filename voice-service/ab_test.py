"""对照实验：区分 ASR 误差来自「TTS 音质」还是「ASR 能力」。

同一批参考文本，分别用两套音频测：
  A) piper zh_CN-huayan-medium 合成（bench_out/）
  B) Windows SAPI Microsoft Huihui 合成（bench_out_sapi/）—— 发音更标准

若 B 的 CER 显著低于 A，说明 A 的高 CER 主要是 piper 中文发音不准，
而非 whisper 识别能力不足。真人说话的准确率应介于两者之间、更接近 B。
"""
import os
import sys
import time
import json
import wave

os.environ.setdefault("HF_ENDPOINT", "https://hf-mirror.com")
import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import cer, wav_duration, load_wav_16k, log

HERE = os.path.dirname(os.path.abspath(__file__))

TEXTS = [
    "你好呀，我是小猪。",
    "今天天气真不错，我们一起去公园玩吧。",
    "兵马俑在陕西西安，是两千多年前秦始皇的地下军队，一共有八千多件呢。",
    "你可以右键点我，选语音输入，然后对我说话，我就能听懂啦。",
]

SETS = {
    "A_piper": (os.path.join(HERE, "bench_out"), "tts_{}.wav"),
    "B_sapi": (os.path.join(HERE, "bench_out_sapi"), "sapi_{}.wav"),
}

MODELS = ["base", "small", "medium"]


def main():
    from faster_whisper import WhisperModel

    results = {}
    for name in MODELS:
        log(f"\n{'='*66}\n模型: {name} (int8, CPU)\n{'='*66}")
        try:
            t0 = time.perf_counter()
            model = WhisperModel(name, device="cpu", compute_type="int8")
            load_s = time.perf_counter() - t0
        except Exception as e:
            log(f"  跳过（加载失败）: {type(e).__name__}: {str(e)[:150]}")
            continue

        results[name] = {"load_s": round(load_s, 2), "sets": {}}
        for set_name, (folder, pattern) in SETS.items():
            log(f"\n  --- 音频来源: {set_name} ---")
            cers, rtfs = [], []
            for i, ref in enumerate(TEXTS):
                path = os.path.join(folder, pattern.format(i))
                if not os.path.exists(path):
                    log(f"    [{i}] 缺文件，跳过")
                    continue
                dur = wav_duration(path)
                audio = load_wav_16k(path)
                t0 = time.perf_counter()
                segs, _ = model.transcribe(audio, language="zh", beam_size=5,
                                           vad_filter=False,
                                           initial_prompt="以下是普通话的句子。")
                hyp = "".join(s.text for s in segs).strip()
                infer = time.perf_counter() - t0
                e = cer(ref, hyp)
                rtf = infer / dur if dur > 0 else float("inf")
                cers.append(e)
                rtfs.append(rtf)
                log(f"    [{i}] {dur:5.2f}s 推理{infer:6.3f}s RTF={rtf:.4f} CER={e*100:6.2f}%")
                log(f"        参考: {ref}")
                log(f"        识别: {hyp}")
            if cers:
                avg_cer = sum(cers) / len(cers)
                avg_rtf = sum(rtfs) / len(rtfs)
                results[name]["sets"][set_name] = {
                    "avg_cer_pct": round(avg_cer * 100, 2),
                    "avg_rtf": round(avg_rtf, 4),
                    "realtime_x": round(1 / avg_rtf, 2) if avg_rtf > 0 else None,
                }
                log(f"    → {set_name}: 平均CER {avg_cer*100:.2f}%  平均RTF {avg_rtf:.4f}"
                    f"（实时的 {1/avg_rtf:.2f} 倍）")
        del model

    # 汇总对比表
    log(f"\n\n{'='*66}\n汇总：CER 对比（A=piper合成音 / B=SAPI标准发音）\n{'='*66}")
    log(f"{'模型':<10}{'A_piper CER':>14}{'B_sapi CER':>14}{'差值':>10}{'B的RTF':>10}{'B实时倍数':>12}")
    for name, d in results.items():
        a = d["sets"].get("A_piper", {})
        b = d["sets"].get("B_sapi", {})
        if a and b:
            log(f"{name:<10}{a['avg_cer_pct']:>13.2f}%{b['avg_cer_pct']:>13.2f}%"
                f"{a['avg_cer_pct']-b['avg_cer_pct']:>9.2f}%{b['avg_rtf']:>10.4f}"
                f"{b['realtime_x']:>11.2f}x")

    out = os.path.join(HERE, "ab_result.json")
    with open(out, "w", encoding="utf-8") as f:
        json.dump(results, f, ensure_ascii=False, indent=2)
    log(f"\n结果已保存: {out}")


if __name__ == "__main__":
    main()
