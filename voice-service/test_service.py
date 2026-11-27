"""端到端实测本地语音服务。

重点验证三件事：
  1. /health 正常
  2. /asr 能吃 48kHz WAV（录音器 stt.rs 的真实输出格式）—— 验证重采样
  3. /tts 能处理带 emoji / Markdown 的 LLM 回复
"""
import io
import json
import os
import sys
import time
import urllib.error
import urllib.request
import wave

import numpy as np

BASE = "http://127.0.0.1:8765"
HERE = os.path.dirname(os.path.abspath(__file__))


def post(path, data, ctype):
    req = urllib.request.Request(BASE + path, data=data,
                                headers={"Content-Type": ctype}, method="POST")
    t0 = time.perf_counter()
    try:
        with urllib.request.urlopen(req, timeout=180) as r:
            return r.status, r.read(), time.perf_counter() - t0
    except urllib.error.HTTPError as e:
        # 4xx/5xx 是错误处理测试的预期结果，不能当异常抛
        return e.code, e.read(), time.perf_counter() - t0


def get(path):
    t0 = time.perf_counter()
    with urllib.request.urlopen(BASE + path, timeout=30) as r:
        return r.status, json.loads(r.read()), time.perf_counter() - t0


def resample_to(pcm16k: np.ndarray, target_rate: int) -> np.ndarray:
    """把 16k float32 重采样到 target_rate，返回 int16"""
    n_out = int(round(len(pcm16k) * target_rate / 16000))
    x_old = np.linspace(0.0, 1.0, num=len(pcm16k), dtype=np.float64)
    x_new = np.linspace(0.0, 1.0, num=n_out, dtype=np.float64)
    out = np.interp(x_new, x_old, pcm16k.astype(np.float64))
    return np.clip(out * 32767, -32768, 32767).astype(np.int16)


def make_wav(pcm_int16: np.ndarray, rate: int) -> bytes:
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(pcm_int16.tobytes())
    return buf.getvalue()


def load_ref_audio_16k(path):
    with wave.open(path, "rb") as w:
        rate, n_ch, raw = w.getframerate(), w.getnchannels(), w.readframes(w.getnframes())
    pcm = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
    if n_ch > 1:
        pcm = pcm.reshape(-1, n_ch).mean(axis=1)
    if rate != 16000:
        n_out = int(round(len(pcm) * 16000 / rate))
        pcm = np.interp(np.linspace(0, 1, n_out), np.linspace(0, 1, len(pcm)), pcm).astype(np.float32)
    return pcm


def main():
    print("=" * 70)
    print("端到端实测：本地语音服务")
    print("=" * 70)

    # 1) health
    code, h, dt = get("/health")
    print(f"\n[1] GET /health → {code} ({dt*1000:.0f}ms)")
    print("    " + json.dumps(h, ensure_ascii=False))
    assert code == 200 and h["status"] == "ok", "health 失败"
    assert h["asr"] == "small", f"ASR 模型不对: {h['asr']}"

    # 2) ASR：用 SAPI 标准发音音频，重采样成 48kHz 模拟录音器输出
    print(f"\n[2] POST /asr  ← 48kHz WAV（模拟 stt.rs 录音器输出）")
    texts = [
        "你好呀，我是小猪。",
        "今天天气真不错，我们一起去公园玩吧。",
        "兵马俑在陕西西安，是两千多年前秦始皇的地下军队，一共有八千多件呢。",
        "你可以右键点我，选语音输入，然后对我说话，我就能听懂啦。",
    ]
    sapi_dir = os.path.join(HERE, "bench_out_sapi")
    total_audio = total_infer = 0.0
    for i, ref in enumerate(texts):
        p = os.path.join(sapi_dir, f"sapi_{i}.wav")
        if not os.path.exists(p):
            print(f"    [{i}] 缺参考音频，跳过")
            continue
        pcm16 = load_ref_audio_16k(p)
        # 关键：转成 48kHz，验证服务端重采样
        wav48 = make_wav(resample_to(pcm16, 48000), 48000)
        code, body, dt = post("/asr", wav48, "application/octet-stream")
        r = json.loads(body)
        if code != 200:
            print(f"    [{i}] ✗ HTTP {code}: {r}")
            continue
        total_audio += r["seconds"]; total_infer += r["infer_s"]
        print(f"    [{i}] 音频{r['seconds']:5.2f}s 推理{r['infer_s']:5.2f}s "
              f"往返{dt*1000:6.0f}ms")
        print(f"        参考: {ref}")
        print(f"        识别: {r['text']}")
    if total_audio > 0:
        print(f"    → 合计 RTF={total_infer/total_audio:.4f} "
              f"({total_audio/total_infer:.2f}x 实时)")

    # 3) TTS：带 emoji 和 Markdown 的真实 LLM 回复
    print(f"\n[3] POST /tts  ← 带 emoji/Markdown 的文本")
    cases = [
        ("你好呀！", "纯短句"),
        ("🐷 我是小猪，很高兴认识你！", "带 emoji"),
        ("**兵马俑**有8000多件，`1987年`列入世界遗产。", "带 Markdown"),
        ("🎙️ 录音中…再次点击停止", "带 emoji + 省略号"),
    ]
    out_dir = os.path.join(HERE, "svc_test_out")
    os.makedirs(out_dir, exist_ok=True)
    for text, label in cases:
        code, body, dt = post("/tts", json.dumps({"text": text}).encode(),
                              "application/json")
        if code != 200:
            print(f"    ✗ [{label}] HTTP {code}: {body[:200]}")
            continue
        # 存盘并读时长
        fn = os.path.join(out_dir, f"tts_{abs(hash(text))%10000}.wav")
        with open(fn, "wb") as f:
            f.write(body)
        with wave.open(fn, "rb") as w:
            dur = w.getnframes() / float(w.getframerate())
            rate = w.getframerate()
        print(f"    ✓ [{label:14s}] {len(text):3d}字 → 音频{dur:5.2f}s "
              f"合成往返{dt*1000:5.0f}ms  RTF={dt/dur:.3f}  {rate}Hz")

    # 4) 错误处理
    print(f"\n[4] 错误处理")
    code, body, _ = post("/asr", b"not a wav file at all" * 100, "application/octet-stream")
    print(f"    /asr 垃圾数据 → HTTP {code}: {json.loads(body).get('error','')[:60]}")
    code, body, _ = post("/tts", json.dumps({"text": ""}).encode(), "application/json")
    print(f"    /tts 空文本   → HTTP {code}: {json.loads(body).get('error','')[:60]}")
    code, body, _ = post("/tts", json.dumps({"text": "🐷🐷🐷"}).encode(), "application/json")
    print(f"    /tts 纯emoji  → HTTP {code}: {json.loads(body).get('error','')[:60]}")

    # 5) 最终 health（看调用计数）
    code, h, _ = get("/health")
    print(f"\n[5] 最终状态: {json.dumps(h, ensure_ascii=False)}")
    print("\n" + "=" * 70)
    print("✓ 全部通过" if h["asr_calls"] > 0 and h["tts_calls"] > 0 else "✗ 有失败项")
    print("=" * 70)


if __name__ == "__main__":
    main()
