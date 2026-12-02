#!/usr/bin/env python3
"""Sign the knowledge-base data files for the app's auto-updater.

Produces core/data/manifest.json:
  {"files": {"vocab.json": "<sha256>", ...}, "sig": "<base64 RSA-SHA256>"}

The signature covers the canonical JSON of the "files" object (sorted keys,
compact separators). The app verifies it with the public key shipped in
android/assets/kb_signing_pub.pem BEFORE accepting any downloaded file, and
checks each file's SHA-256 against the manifest — a hijacked mirror can no
longer inject content.

Usage (after editing any core/data/*.json, before git push):
  python tools/sign_kb.py --key C:/WoS_AI/keys/pipig_kb_signing.pem

The private key NEVER goes into the repo.
"""
import argparse
import base64
import hashlib
import json
import os
import subprocess
import sys
import tempfile

DATA_FILES = ["vocab.json", "textbooks.json", "exercises.json"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--key", required=True, help="RSA private key PEM (outside the repo)")
    ap.add_argument("--openssl", default="openssl")
    args = ap.parse_args()

    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    data_dir = os.path.join(root, "core", "data")

    files = {}
    for name in DATA_FILES:
        path = os.path.join(data_dir, name)
        with open(path, "rb") as f:
            files[name] = hashlib.sha256(f.read()).hexdigest()

    body = json.dumps(files, sort_keys=True, separators=(",", ":")).encode("utf-8")
    with tempfile.NamedTemporaryFile(delete=False, suffix=".bin") as tf:
        tf.write(body)
        body_path = tf.name
    try:
        sig = subprocess.run(
            [args.openssl, "dgst", "-sha256", "-sign", args.key, body_path],
            check=True, capture_output=True,
        ).stdout
    finally:
        os.unlink(body_path)

    manifest = {"files": files, "sig": base64.b64encode(sig).decode("ascii")}
    out = os.path.join(data_dir, "manifest.json")
    with open(out, "w", encoding="utf-8") as f:
        json.dump(manifest, f, indent=2)
    print(f"signed {len(files)} files -> {out}")
    for name, h in files.items():
        print(f"  {name}: {h[:16]}…")


if __name__ == "__main__":
    sys.exit(main())