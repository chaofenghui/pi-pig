"""受控对照：服务已停，单配置重复测量，判断 RTF 劣化是否来自热降频。

同一配置连续跑 3 轮，每轮之间不休息。若逐轮变慢 → 热降频；
若稳定在 ~0.83 → 与后台服务无关，是当前系统负载/散热的稳态水平。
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

print(f"音频 {len(wavs)} 段 / {total_audio:.2f}s   (服务已停止)")
print(f"\n{'轮次':>6}{'总推理s':>10}{'RTF':>9}{'实时倍数':>10}")
print("-" * 38)

t_load = time.perf_counter()
model = WhisperModel("small", device="cpu", compute_type="int8", cpu_threads=8)
print(f"模型加载: {time.perf_counter()-t_load:.2f}s")

rtfs = []
for rnd in range(1, 4):
    infer = 0.0
    for audio, _ref in audios:
        t1 = time.perf_counter()
        segs, _ = model.transcribe(audio, language="zh", beam_size=1,
                                   vad_filter=False,
                                   initial_prompt="以下是普通话的句子。")
        _ = "".join(s.text for s in segs)
        infer += time.perf_counter() - t1
    rtf = infer / total_audio
    rtfs.append(rtf)
    print(f"{rnd:>6}{infer:>10.2f}{rtf:>9.4f}{1/rtf:>9.2f}x")

print("-" * 38)
drift = (rtfs[-1] - rtfs[0]) / rtfs[0] * 100
print(f"首轮 RTF={rtfs[0]:.4f}  末轮 RTF={rtfs[-1]:.4f}  变化 {drift:+.1f}%")
if drift > 15:
    print("→ 逐轮明显变慢 = 热降频（笔记本散热限制）")
elif drift < -15:
    print("→ 逐轮变快 = 首轮有额外开销，稳态更快")
else:
    print("→ 各轮稳定 = 这就是当前系统状态下的稳态性能")
print(f"\n对照：空载 benchmark 曾测得 RTF=0.3279")
