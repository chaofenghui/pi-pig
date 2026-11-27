"""端侧语音服务 — 给 pi-agent (Pi Pig) 用的本地 ASR + TTS。

设计要点：
  * 模型启动时加载一次并常驻内存，避免每次请求 2~4s 的冷启动
  * 推理是 CPU 密集同步操作，用 `def`（非 async）端点让 FastAPI 丢到线程池，
    不阻塞事件循环；再加一把全局锁串行化——whisper/piper 的模型对象非线程安全，
    且桌面宠物场景一次只有一句话，排队没有代价
  * ASR 参数用 benchmark 实测的最优值：small + int8 + beam=1 + threads=8
  * 自己解码 WAV 并重采样到 16kHz，绕开 av 19.x 与 faster-whisper 的 API 不兼容

接口：
  GET  /health        → {"status":"ok", ...}
  POST /asr           → body: WAV 字节; resp: {"text": "...", "seconds": n, "infer_s": n}
  POST /tts           → body: {"text": "..."}; resp: WAV 字节 (22050Hz/16bit/mono)

启动：python server.py  (默认 127.0.0.1:8765)
"""
import argparse
import io
import os
import re
import sys
import threading
import time
import wave

# huggingface.co 在本机不可达，必须走镜像
os.environ.setdefault("HF_ENDPOINT", "https://hf-mirror.com")
os.environ.setdefault("HF_HUB_DISABLE_SYMLINKS_WARNING", "1")

import numpy as np
from fastapi import FastAPI, Request, Response
from fastapi.responses import JSONResponse

HERE = os.path.dirname(os.path.abspath(__file__))
PIPER_MODEL = os.path.join(HERE, "models", "piper", "zh_CN-huayan-medium.onnx")

# benchmark 实测最优配置（见 tuning_result.json）
ASR_MODEL = os.environ.get("PIG_ASR_MODEL", "small")
ASR_BEAM = int(os.environ.get("PIG_ASR_BEAM", "1"))
ASR_THREADS = int(os.environ.get("PIG_ASR_THREADS", "8"))
ASR_PROMPT = "以下是普通话的句子。"

app = FastAPI(title="Pi Pig Local Voice", version="1.0")

# 模型句柄 + 串行化锁
_asr_model = None
_tts_voice = None
_lock = threading.Lock()
_stats = {"asr_calls": 0, "tts_calls": 0, "started_at": time.time()}


# ---------------------------------------------------------------- WAV 处理
def decode_wav_to_16k(data: bytes) -> np.ndarray:
    """解码任意采样率的 16bit PCM WAV → 16kHz float32 单声道。

    录音器（stt.rs）输出设备原生采样率，通常是 48kHz，必须重采样，
    否则 whisper 会按 16kHz 解读导致语速错乱、输出垃圾。
    """
    with wave.open(io.BytesIO(data), "rb") as w:
        n_ch = w.getnchannels()
        sw = w.getsampwidth()
        rate = w.getframerate()
        n_frames = w.getnframes()
        raw = w.readframes(n_frames)

    if sw != 2:
        raise ValueError(f"只支持 16bit PCM，实际 sampwidth={sw} 字节")
    if n_frames == 0 or not raw:
        raise ValueError("WAV 里没有音频数据")

    pcm = np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32768.0
    if n_ch > 1:
        pcm = pcm.reshape(-1, n_ch).mean(axis=1)

    if rate == 16000:
        return pcm

    # 线性插值重采样
    n_out = int(round(len(pcm) * 16000 / rate))
    if n_out <= 1:
        return pcm
    x_old = np.linspace(0.0, 1.0, num=len(pcm), dtype=np.float64)
    x_new = np.linspace(0.0, 1.0, num=n_out, dtype=np.float64)
    return np.interp(x_new, x_old, pcm).astype(np.float32)


# ---------------------------------------------------------------- 模型加载
def load_models():
    global _asr_model, _tts_voice
    from faster_whisper import WhisperModel

    t0 = time.perf_counter()
    _asr_model = WhisperModel(ASR_MODEL, device="cpu", compute_type="int8",
                              cpu_threads=ASR_THREADS)
    asr_s = time.perf_counter() - t0
    print(f"[voice] ASR 就绪: faster-whisper {ASR_MODEL} int8 "
          f"beam={ASR_BEAM} threads={ASR_THREADS} ({asr_s:.2f}s)", flush=True)

    if os.path.exists(PIPER_MODEL):
        from piper import PiperVoice
        t0 = time.perf_counter()
        _tts_voice = PiperVoice.load(PIPER_MODEL)
        print(f"[voice] TTS 就绪: piper zh_CN-huayan-medium "
              f"({time.perf_counter()-t0:.2f}s)", flush=True)
    else:
        print(f"[voice] ⚠ TTS 模型缺失: {PIPER_MODEL}", flush=True)

    # 预热：首次推理有额外初始化开销，用静音/短句跑一遍把它吃掉
    # ASR 和 TTS 都要预热，否则用户第一次用会多等几秒
    try:
        with _lock:
            _asr_model.transcribe(np.zeros(16000, dtype=np.float32),
                                  language="zh", beam_size=ASR_BEAM)
        print("[voice] ASR 预热完成", flush=True)
    except Exception as e:
        print(f"[voice] ASR 预热失败（不影响使用）: {e}", flush=True)

    if _tts_voice is not None:
        try:
            with _lock:
                buf = io.BytesIO()
                with wave.open(buf, "wb") as wf:
                    _tts_voice.synthesize_wav("预热", wf)
            print("[voice] TTS 预热完成", flush=True)
        except Exception as e:
            print(f"[voice] TTS 预热失败（不影响使用）: {e}", flush=True)


# ---------------------------------------------------------------- 接口
@app.get("/health")
def health():
    return {
        "status": "ok",
        "asr": ASR_MODEL if _asr_model is not None else None,
        "tts": "piper-zh_CN-huayan-medium" if _tts_voice is not None else None,
        "backend": "local",
        "uptime_s": round(time.time() - _stats["started_at"], 1),
        "asr_calls": _stats["asr_calls"],
        "tts_calls": _stats["tts_calls"],
    }


@app.post("/asr")
async def asr(request: Request):
    """body = 原始 WAV 字节（application/octet-stream）"""
    if _asr_model is None:
        return JSONResponse({"error": "ASR 模型未加载"}, status_code=503)

    data = await request.body()
    if len(data) < 1000:
        return JSONResponse({"error": "录音太短或不是有效 WAV"}, status_code=400)

    try:
        audio = decode_wav_to_16k(data)
    except Exception as e:
        return JSONResponse({"error": f"WAV 解码失败: {e}"}, status_code=400)

    dur = len(audio) / 16000.0
    t0 = time.perf_counter()
    with _lock:
        segments, _info = _asr_model.transcribe(
            audio, language="zh", beam_size=ASR_BEAM,
            vad_filter=False, initial_prompt=ASR_PROMPT)
        # 生成器必须消费完才算推理结束
        text = "".join(s.text for s in segments).strip()
    infer = time.perf_counter() - t0

    _stats["asr_calls"] += 1
    print(f"[asr] 音频{dur:.2f}s 推理{infer:.2f}s RTF={infer/dur:.3f} "
          f"→ {text[:60]}", flush=True)
    return {"text": text, "seconds": round(dur, 3), "infer_s": round(infer, 3)}


@app.post("/tts")
async def tts(request: Request):
    """body = {"text": "..."}; 返回 WAV 字节"""
    if _tts_voice is None:
        return JSONResponse({"error": "TTS 模型未加载"}, status_code=503)

    try:
        payload = await request.json()
    except Exception:
        return JSONResponse({"error": "请求体不是合法 JSON"}, status_code=400)

    text = (payload.get("text") or "").strip()
    if not text:
        return JSONResponse({"error": "text 为空"}, status_code=400)

    # 去掉 emoji 和 Markdown 残留——piper 会把这些念出来或卡住
    text = clean_for_speech(text)
    if not text:
        return JSONResponse({"error": "清洗后没有可朗读的内容"}, status_code=400)

    t0 = time.perf_counter()
    buf = io.BytesIO()
    with _lock:
        with wave.open(buf, "wb") as wf:
            _tts_voice.synthesize_wav(text, wf)
    audio = buf.getvalue()
    synth = time.perf_counter() - t0

    _stats["tts_calls"] += 1
    with wave.open(io.BytesIO(audio), "rb") as wf:
        dur = wf.getnframes() / float(wf.getframerate())
    print(f"[tts] {len(text)}字 → 音频{dur:.2f}s 合成{synth:.2f}s "
          f"RTF={synth/dur:.3f}", flush=True)

    return Response(content=audio, media_type="audio/wav")


# ---------------------------------------------------------------- 文本清洗
_EMOJI = re.compile(
    "[\U0001F000-\U0001FAFF\U00002600-\U000027BF\U0001F1E6-\U0001F1FF"
    "\U00002190-\U000021FF\U00002B00-\U00002BFF\uFE0F\u200d]+")
_MD = re.compile(r"[*_`#>\[\](){}|~\-]{1,}")


def clean_for_speech(text: str) -> str:
    """LLM 回复里常有 emoji / Markdown 符号，直接喂给 piper 会念出怪音或卡住。"""
    text = _EMOJI.sub("", text)
    text = _MD.sub("", text)
    text = re.sub(r"\s+", " ", text).strip()
    # piper 对超长文本内存和延迟都会涨，按句切到合理长度
    return text[:600]


# ---------------------------------------------------------------- 入口
def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument("--log-file", default=None,
                    help="同时把日志写到这个文件（供启动脚本使用，"
                         "避开 PowerShell 重定向会持有句柄导致脚本不返回的问题）")
    args = ap.parse_args()

    if args.log_file:
        # 行缓冲，保证外部能实时 tail 到
        fh = open(args.log_file, "a", encoding="utf-8", buffering=1)
        # 用 -WindowStyle Hidden 启动时进程可能根本没有控制台，
        # 此时 sys.__stdout__ 是 None，直接写会抛 AttributeError
        _real_out = sys.__stdout__
        _real_err = sys.__stderr__

        class _Tee:
            """同时写控制台和日志文件。

            必须用 __getattr__ 代理未知属性：uvicorn 配置日志时会调
            sys.stdout.isatty()，logging 还可能碰 encoding / fileno 等。
            少了这些属性会直接让 uvicorn.run() 抛 ValueError 而启动失败。
            """

            def __init__(self, real):
                # 用 object.__setattr__ 避开下面重写的 __getattr__
                object.__setattr__(self, "_real", real)

            def write(self, s):
                if self._real is not None:
                    try:
                        self._real.write(s)
                    except Exception:
                        pass
                try:
                    fh.write(s)
                except Exception:
                    pass

            def flush(self):
                if self._real is not None:
                    try:
                        self._real.flush()
                    except Exception:
                        pass
                try:
                    fh.flush()
                except Exception:
                    pass

            def isatty(self):
                # 无控制台（-WindowStyle Hidden / WMI 启动）时一律返回 False，
                # 让 uvicorn 关掉彩色输出而不是报错
                if self._real is None:
                    return False
                try:
                    return bool(self._real.isatty())
                except Exception:
                    return False

            def writable(self):
                return True

            def __getattr__(self, name):
                # 其余属性（encoding / errors / fileno …）全部转发给真实流；
                # 没有真实流时给个安全默认值，不能让调用方拿到 None 再炸一次
                real = object.__getattribute__(self, "_real")
                if real is not None and hasattr(real, name):
                    return getattr(real, name)
                if name == "encoding":
                    return "utf-8"
                raise AttributeError(name)

        sys.stdout = _Tee(_real_out)
        sys.stderr = _Tee(_real_err)

    import uvicorn
    load_models()
    print(f"[voice] 监听 http://{args.host}:{args.port}", flush=True)
    # workers 必须为 1：模型常驻在进程内存里，多 worker 会各加载一份
    uvicorn.run(app, host=args.host, port=args.port, workers=1, log_level="warning")


if __name__ == "__main__":
    main()
