#!/usr/bin/env python3
"""Publish a PiPig release for the app's in-app self-updater.

Steps:
  1. hash dist/PiPig-android.apk (SHA-256)
  2. upload it as a GitHub Release asset (tag v<versionName>)
  3. sign an update.json {info:{versionCode,versionName,sha256,url,notes}, sig}
     with the SAME RSA key the knowledge base uses; the app verifies the
     signature before trusting anything (tools/../android/assets pubkey)
  4. write update.json at the repo root — commit+push it, pads pick it up
     on their daily check (raw.githubusercontent + gh mirrors)

Usage:
  python tools/publish_release.py --key C:/WoS_AI/keys/pipig_kb_signing.pem \
      --version-name 0.16.0 --version-code 18 --notes "更新说明"

GitHub auth: uses `git credential fill` (same wincred store as git push),
never prints the token. Private key never enters the repo.
"""
import argparse
import base64
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import urllib.request

REPO = "chaofenghui/pi-pig"
API = "https://api.github.com"


def git_token():
    p = subprocess.run(
        ["git", "-c", "credential.helper=wincred", "credential", "fill"],
        input="protocol=https\nhost=github.com\n\n",
        capture_output=True, text=True, check=True)
    for line in p.stdout.splitlines():
        if line.startswith("password="):
            return line[len("password="):]
    raise RuntimeError("no github credential in git credential store")


def gh(method, path, token, data=None, ctype="application/json"):
    url = path if path.startswith("http") else API + path
    body = None
    if data is not None:
        body = data if isinstance(data, bytes) else json.dumps(data).encode()
    req = urllib.request.Request(url, data=body, method=method)
    req.add_header("Authorization", "Bearer " + token)
    req.add_header("Accept", "application/vnd.github+json")
    if body is not None:
        req.add_header("Content-Type", ctype)
    with urllib.request.urlopen(req, timeout=600) as r:
        raw = r.read()
        return json.loads(raw) if raw else {}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--key", required=True)
    ap.add_argument("--version-name", required=True)
    ap.add_argument("--version-code", required=True, type=int)
    ap.add_argument("--notes", default="")
    ap.add_argument("--apk", default="dist/PiPig-android.apk")
    ap.add_argument("--openssl", default="openssl")
    args = ap.parse_args()

    apk = os.path.abspath(args.apk)
    data = open(apk, "rb").read()
    sha = hashlib.sha256(data).hexdigest()
    tag = "v" + args.version_name
    print(f"APK {len(data)} bytes sha256={sha[:16]}…")

    token = git_token()

    # release: reuse if the tag already exists (re-publish same version)
    try:
        rel = gh("GET", f"/repos/{REPO}/releases/tags/{tag}", token)
    except urllib.error.HTTPError:
        rel = gh("POST", f"/repos/{REPO}/releases", token,
                 {"tag_name": tag, "name": "PiPig " + tag, "body": args.notes})
    # drop an old asset with the same name, then upload
    for a in rel.get("assets", []):
        if a["name"] == "PiPig-android.apk":
            gh("DELETE", f"/repos/{REPO}/releases/assets/{a['id']}", token)
    up = gh("POST",
            rel["upload_url"].split("{")[0] + "?name=PiPig-android.apk",
            token, data, ctype="application/vnd.android.package-archive")
    url = up["browser_download_url"]
    print("asset:", url)

    # signed update manifest — canonical form MUST match AppUpdater.kt:
    # all values as strings, sorted keys, compact {"k":"v",...}
    info = {
        "versionCode": str(args.version_code),
        "versionName": args.version_name,
        "sha256": sha,
        "url": url,
        "notes": args.notes,
    }
    canonical = "{" + ",".join(
        f'"{k}":"{json.dumps(info[k], ensure_ascii=False)[1:-1]}"'
        for k in sorted(info)) + "}"
    with tempfile.NamedTemporaryFile("wb", delete=False, suffix=".bin") as f:
        f.write(canonical.encode("utf-8"))
        body_path = f.name
    try:
        sig = subprocess.run(
            [args.openssl, "dgst", "-sha256", "-sign", args.key, body_path],
            capture_output=True, check=True).stdout
    finally:
        os.unlink(body_path)
    manifest = {"info": info, "sig": base64.b64encode(sig).decode()}
    out = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "update.json")
    with open(out, "w", encoding="utf-8") as f:
        json.dump(manifest, f, ensure_ascii=False, indent=1)
    print("wrote", out)
    print("NOW: git add update.json && git commit && git push")
    return 0


if __name__ == "__main__":
    sys.exit(main())