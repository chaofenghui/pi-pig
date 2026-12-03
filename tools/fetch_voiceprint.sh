#!/usr/bin/env sh
# Fetch the voiceprint runtime + model (not committed — re-downloadable).
# Run once before build-apk.ps1 on a fresh checkout.
#
# 1. CAM++ Chinese speaker-embedding model (28MB) -> android/assets/
# 2. sherpa-onnx native libs (extracted from the official speaker-ID APK)
#    -> tools/sherpa-libs/
set -e
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$ROOT/tools/speaker" "$ROOT/tools/sherpa-libs" "$ROOT/android/assets"

MODEL_URL="https://hf-mirror.com/csukuangfj/speaker-embedding-models/resolve/main/3dspeaker_speech_campplus_sv_zh-cn_16k-common.onnx"
APK_URL="https://hf-mirror.com/csukuangfj/sherpa-onnx-apk/resolve/main/speaker-identification/1.12.22/sherpa-onnx-1.12.22-arm64-v8a-zh-speaker-identification-3dspeaker-campplus_sv_zh-cn_16k-common.apk"

if [ ! -f "$ROOT/android/assets/campplus_zh.onnx" ]; then
  echo "[1/2] downloading CAM++ zh model..."
  curl -sL --max-time 300 -o "$ROOT/android/assets/campplus_zh.onnx" "$MODEL_URL"
fi

if [ ! -f "$ROOT/tools/sherpa-libs/libsherpa-onnx-jni.so" ]; then
  echo "[2/2] downloading sherpa-onnx APK + extracting libs..."
  curl -sL --max-time 300 -o "$ROOT/tools/speaker/sherpa-sid.apk" "$APK_URL"
  unzip -o -j "$ROOT/tools/speaker/sherpa-sid.apk" \
    "lib/arm64-v8a/libonnxruntime.so" "lib/arm64-v8a/libsherpa-onnx-jni.so" \
    -d "$ROOT/tools/sherpa-libs/"
fi
echo "done. now run android/build-apk.ps1"