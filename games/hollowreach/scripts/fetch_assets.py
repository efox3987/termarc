#!/usr/bin/env python3
"""Download Hollowreach's CC0 assets (Poly Haven, 1k JPEG/HDR/glTF) into ../assets.

Usage: python3 games/hollowreach/scripts/fetch_assets.py [--lock] [--check]
  --lock   (re)write assets.lock from the API (md5 + size of every file)
  --check  verify files on disk against assets.lock, download nothing
Default: download whatever is missing or wrong, verifying md5s against assets.lock.
Standard library only; sends a generic User-Agent.
"""
import hashlib, json, os, sys, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
ASSETS = os.path.join(ROOT, "assets")
MANIFEST = os.path.join(ROOT, "assets.manifest")
LOCK = os.path.join(ROOT, "assets.lock")
API = "https://api.polyhaven.com/files/"
UA = {"User-Agent": "termarc-asset-fetch"}
RES = "1k"
MAPS = ("Diffuse", "nor_gl", "arm")  # albedo, OpenGL normals, AO/roughness/metal


def get(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=60) as r:
        return r.read()


def manifest():
    for line in open(MANIFEST):
        line = line.split("#", 1)[0].split()
        if len(line) >= 2:
            yield line[0], line[1]


def files_for(kind, ident, info):
    """(relative path, url, md5, size) for one asset."""
    if kind == "texture":
        for m in MAPS:
            f = info[m][RES]["jpg"]
            yield f"textures/{ident}/{ident}_{m.lower()}_{RES}.jpg", f["url"], f["md5"], f["size"]
    elif kind == "hdri":
        f = info["hdri"][RES]["hdr"]
        yield f"hdris/{ident}_{RES}.hdr", f["url"], f["md5"], f["size"]
    elif kind == "model":
        g = info["gltf"][RES]["gltf"]
        yield f"models/{ident}/{ident}.gltf", g["url"], g["md5"], g["size"]
        for rel, f in g["include"].items():
            yield f"models/{ident}/{rel}", f["url"], f["md5"], f["size"]


def lock():
    entries = []
    for kind, ident in manifest():
        if kind == "manual":
            continue
        info = json.loads(get(API + ident))
        for rel, url, md5, size in files_for(kind, ident, info):
            entries.append({"path": rel, "url": url, "md5": md5, "size": size, "id": ident})
        print(f"locked {kind} {ident}", file=sys.stderr)
    json.dump(entries, open(LOCK, "w"), indent=1)
    print(f"{len(entries)} files, {sum(e['size'] for e in entries) / 1e6:.1f} MB", file=sys.stderr)


def md5(path):
    h = hashlib.md5()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def sync(check_only):
    entries = json.load(open(LOCK))
    bad = 0
    for e in entries:
        p = os.path.join(ASSETS, e["path"])
        if os.path.exists(p) and md5(p) == e["md5"]:
            continue
        if check_only:
            print(f"missing or changed: {e['path']}")
            bad += 1
            continue
        os.makedirs(os.path.dirname(p), exist_ok=True)
        data = get(e["url"])
        if hashlib.md5(data).hexdigest() != e["md5"]:
            sys.exit(f"checksum mismatch for {e['url']}")
        open(p, "wb").write(data)
        print(f"fetched {e['path']} ({len(data) / 1e6:.1f} MB)", file=sys.stderr)
    for kind, ident in manifest():
        if kind == "manual" and not os.path.isdir(os.path.join(ASSETS, ident)):
            print(f"manual download needed: {ident} (see assets.manifest)", file=sys.stderr)
    return bad


if __name__ == "__main__":
    if "--lock" in sys.argv:
        lock()
    else:
        sys.exit(1 if sync("--check" in sys.argv) else 0)
