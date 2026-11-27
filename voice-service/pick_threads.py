"""当前负载下 threads=4 vs 8 的直接对比，为服务默认值定档。

依据：tune_threads 在 18% 负载时 threads=4 (0.734) 优于 8 (0.831)，
怀疑高负载下少线程因减少抢占同步开销而更快。此处复测确认。
"""
import os
import sys
import time

os.environ.setdefault("HF_ENDPOINT", "https://hf-mirror.com")
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from bench import load_wav_16k, wav_duration  # noqa
from ab_test import TEXTS, SETS  # noqa
from faster_whisper import WhisperModel

folder, pattern = SETS["B_sapi"]
wavs = [(os.path.join(folder, pattern.format(i)), TEXTS[i]) for i in range(len(TEXTS))]
wavs = [(p, t) for p, t in wavs if os.path.exists(p)]
total_audio = sum(wav_duration(p) for p, _ in wavs)
audios = [(load_wav_16k(p), r) for p, r in wavs]


def run(threads, rounds=2):
    model = WhisperModel("small", device="cpu", compute_type="int8", cpu_threads=threads)
    best = None
    for _ in range(rounds):
        infer = 0.0
        for audio, _ref in audios:
            t1 = time.perf_counter()
            segs, _ = model.transcribe(audio, language="zh", beam_size=1,
                                       vad_filter=False,
                                       initial_prompt="以下是普通话的句子。")
            _ = "".join(s.text for s in segs)
            infer += time.perf_counter() - t1
        rtf = infer / total_audio
        best = rtf if best is None else min(best, rtf)
    del model
    return best


print(f"音频 {total_audio:.2f}s，每配置跑 2 轮取较优")
print(f"\n{'threads':>8}{'最佳RTF':>10}{'实时倍数':>10}")
print("-" * 30)
res = {}
for th in [4, 8]:
    rtf = run(th)
    res[th] = rtf
    print(f"{th:>8}{rtf:>10.4f}{1/rtf:>9.2f}x")
print("-" * 30)
winner = min(res, key=res.get)
print(f"当前负载下更优: threads={winner} (RTF={res[winner]:.4f})")
