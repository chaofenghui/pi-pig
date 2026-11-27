"""Verify wav_sample_rate() reads the correct offset.

hound writes a canonical RIFF/WAVE PCM header, same layout as Python's `wave`.
Generate real WAVs at several rates and check that bytes 24..28 (LE u32) hold
the sample rate -- which is exactly what the Rust parser reads.
"""
import io
import struct
import wave


def make_wav(rate: int, frames: int = 1600) -> bytes:
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(b"\x00\x00" * frames)
    return buf.getvalue()


def rust_wav_sample_rate(b: bytes) -> int:
    """Mirror of the Rust wav_sample_rate() implementation."""
    if len(b) < 28 or b[0:4] != b"RIFF" or b[8:12] != b"WAVE":
        return 16000
    return struct.unpack("<I", b[24:28])[0]


ok = True
for rate in (16000, 22050, 44100, 48000):
    data = make_wav(rate)
    got = rust_wav_sample_rate(data)
    status = "OK " if got == rate else "FAIL"
    if got != rate:
        ok = False
    print(f"{status} wrote rate={rate:6d}  parsed={got:6d}  (header bytes 24..28 = {data[24:28].hex()})")

# Malformed input must fall back to 16000, not panic
for name, bad in [("empty", b""), ("short", b"RIFFxxxx"), ("not riff", b"XXXX" + b"\x00" * 40)]:
    got = rust_wav_sample_rate(bad)
    status = "OK " if got == 16000 else "FAIL"
    if got != 16000:
        ok = False
    print(f"{status} malformed ({name}) -> fallback {got}")

print()
print("ALL PASS" if ok else "SOME FAILED")
