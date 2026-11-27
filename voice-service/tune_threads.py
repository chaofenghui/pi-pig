"""高负载下的线程数对比：验证 cpu_threads 在 CPU 被抢占时的影响。

背景：benchmark（空载）测得 small/threads=8 的 RTF=0.328，
但服务实测（CPU 负载 55%）RTF=0.68，慢了一倍。
假设：线程数越多，被抢占时的同步等待开销越大；高负载下少线程可能更快。
"""
import os
import sys
import time

os.environ.setdefault("HF_ENDPOINT", "https://hf-mirror.com")
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from bench import load_wav_16k, wav_duration  # noqa
from ab_test import TEXTS, SETS  # noqa

THREAD_SETS = [2, 4, 6, 8, 12]


if __name__ == "__main__":
    from faster_whisper import WhisperModel

    folder, pattern = SETS["B_sapi"]
    wavs = [(os.path.join(folder, pattern.format(i)), TEXTS[i])
            for i in range(len(TEXTS))]
    wavs = [(p, t) for p, t in wavs if os.path.exists(p)]
    total_audio = sum(wav_duration(p) for p, _ in wavs)
    print(f"音频 {len(wavs)} 段 / {total_audio:.2f}s")

    # 记录系统负载
    try:
        import ctypes
        k = ctypes.windll.kernel32
        print(f"逻辑核心数: {k.GetActiveProcessorCount(65535)}")
    except Exception:
        pass

    print(f"\n{'threads':>8}{'加载s':>8}{'总推理s':>10}{'RTF':>9}{'实时倍数':>10}")
    print("-" * 48)
    results = []
    for th in THREAD_SETS:
        t0 = time.perf_counter()
        model = WhisperModel("small", device="cpu", compute_type="int8", cpu_threads=th)
        load_s = time.perf_counter() - t0

        # 跑两轮取第二轮，排除首次推理的抖动
        for rnd in range(2):
            infer = 0.0
            for path, _ref in wavs:
                audio = load_wav_16k(path)
                t1 = time.perf_counter()
                segs, _ = model.transcribe(audio, language="zh", beam_size=1,
                                           vad_filter=False,
                                           initial_prompt="以下是普通话的句子。")
                _ = "".join(s.text for s in segs)
                infer += time.perf_counter() - t1

        rtf = infer / total_audio
        results.append((th, load_s, infer, rtf))
        print(f"{th:>8}{load_s:>8.2f}{infer:>10.2f}{rtf:>9.4f}{1/rtf:>9.2f}x")
        del model

    best = min(results, key=lambda r: r[3])
    print("-" * 48)
    print(f"最快: threads={best[0]}  RTF={best[3]:.4f} ({1/best[3]:.2f}x 实时)")
    print(f"对比 threads=8: "
          f"{[r for r in results if r[0]==8][0][3]:.4f}")
