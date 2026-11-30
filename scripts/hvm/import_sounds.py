#!/usr/bin/env python3
"""Check the sound set of the art session against its manifest and copy it into mods/hvm.

    python3 -I scripts/hvm/import_sounds.py ART_SOUND_DIR       # ART_SOUND_DIR holds manifest.json, music/, voice/, ui/, fx/

The check (it refuses with exit 1 and says why): every file of manifest.json exists; every file of the folder is in the manifest; Ogg Vorbis,
mono, 44.1 kHz; the length is within 0.1 s of the manifest; the limits of the packer (a sound 30 s, all sounds 300 s; a music track 600 s and
12 MiB, all music 1800 s and 40 MiB). The sound id is the file name without the folder and the extension. The result is scripts/hvm/sounds.json,
which make_package.py reads.
"""
import json, os, shutil, subprocess, sys

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
PKG = os.path.abspath(os.path.join(HERE, "..", "..", "mods", "hvm"))

def probe(path):
    out = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_name,sample_rate,channels:format=duration", "-of", "json", path],
                         capture_output=True, text=True, check=True).stdout
    data = json.loads(out)
    stream = data["streams"][0]
    return stream["codec_name"], int(stream["sample_rate"]), int(stream["channels"]), float(data["format"]["duration"])

def main(src):
    manifest = json.load(open(os.path.join(src, "manifest.json")))
    listed = {}
    for kind in ("music", "voice", "ui", "fx"):
        for entry in manifest[kind]:
            listed[entry["file"]] = (kind, entry)
    on_disk = set()
    for folder in ("music", "voice", "ui", "fx"):
        for name in os.listdir(os.path.join(src, folder)):
            on_disk.add(folder + "/" + name)
    problems = []
    for extra in sorted(on_disk - set(listed)):
        problems.append("file not in the manifest: " + extra)
    for missing in sorted(set(listed) - on_disk):
        problems.append("manifest file is missing: " + missing)
    sounds, music = [], []
    total_sound = total_music = 0.0
    bytes_music = 0
    for file, (kind, entry) in sorted(listed.items()):
        if file not in on_disk:
            continue
        path = os.path.join(src, file)
        codec, rate, channels, seconds = probe(path)
        if (codec, rate, channels) != ("vorbis", 44100, 1):
            problems.append("%s: %s %d Hz %d channels (want vorbis, 44100, mono)" % (file, codec, rate, channels))
        if abs(seconds - entry["seconds"]) > 0.1:
            problems.append("%s: %.2f s, the manifest says %s s" % (file, seconds, entry["seconds"]))
        sid = os.path.splitext(os.path.basename(file))[0]
        size = os.path.getsize(path)
        if kind == "music":
            total_music += seconds
            bytes_music += size
            if seconds > 600 or size > 12 * 1024 * 1024:
                problems.append("%s: over the limit of a music track" % file)
            music.append({"id": sid, "file": "assets/music/%s.ogg" % sid, "seconds": round(seconds, 2), "purpose": entry.get("purpose", "")})
        else:
            total_sound += seconds
            if seconds > 30:
                problems.append("%s: over 30 s" % file)
            sounds.append({"id": sid, "file": "assets/sounds/%s/%s.ogg" % (kind, sid), "kind": kind, "seconds": round(seconds, 2),
                           "unit": entry.get("unit", ""), "group": entry.get("group", ""), "text": entry.get("text", ""), "purpose": entry.get("purpose", "")})
    if total_sound > 300 or total_music > 1800 or bytes_music > 40 * 1024 * 1024:
        problems.append("over the total limit: sounds %.0f s, music %.0f s, %d bytes" % (total_sound, total_music, bytes_music))
    ids = [s["id"] for s in sounds] + [m["id"] for m in music]
    if len(ids) != len(set(ids)):
        problems.append("a sound id is used two times (sounds and music share one name space)")
    if problems:
        print("\n".join(problems))
        sys.exit(1)
    for entry in music + sounds:
        kind = entry.get("kind")
        origin = os.path.join(src, "music" if kind is None else kind, os.path.basename(entry["file"]))
        dest = os.path.join(PKG, entry["file"])
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        shutil.copyfile(origin, dest)
    json.dump({"sounds": sounds, "music": music}, open(os.path.join(HERE, "sounds.json"), "w"), indent=1)
    print("%d sounds (%.0f s), %d music tracks (%.0f s, %d bytes)" % (len(sounds), total_sound, len(music), total_music, bytes_music))

if __name__ == "__main__":
    main(sys.argv[1])
