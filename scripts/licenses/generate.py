#!/usr/bin/env python3

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

CLIENTS = [
    ("crates/loom-gui/Cargo.toml", "x86_64-unknown-linux-gnu", "crates/loom-gui/assets/licenses.json"),
    ("crates/loom-mobile/Cargo.toml", "aarch64-linux-android", "android/app/src/main/assets/licenses.json"),
]


def about(manifest, target):
    out = subprocess.run(
        [
            "cargo",
            "about",
            "generate",
            "--format",
            "json",
            "--frozen",
            "--fail",
            "--config",
            str(ROOT / "about.toml"),
            "--manifest-path",
            str(ROOT / manifest),
            "--target",
            target,
        ],
        cwd=ROOT,
        check=True,
        stdout=subprocess.PIPE,
    ).stdout
    return json.loads(out)


def clean(text):
    lines = [line.rstrip() for line in text.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    return "\n".join(lines).strip("\n") + "\n"


def page(krate):
    for key in ("repository", "homepage"):
        url = (krate.get(key) or "").strip()
        if url.startswith(("https://", "http://")):
            return url
    return f"https://crates.io/crates/{krate['name']}/{krate['version']}"


def convert(report):
    packages = {}
    texts = {}
    for crate in report["crates"]:
        krate = crate["package"]
        key = (krate["name"], krate["version"])
        packages[key] = {
            "name": krate["name"],
            "version": krate["version"],
            "license": re.sub(r"\s+", " ", (crate["license"] or krate.get("license") or "").strip()),
            "url": page(krate),
            "licenses": [],
        }
    for license in report["licenses"]:
        text = clean(license["text"])
        digest = hashlib.sha256(text.encode()).hexdigest()[:16]
        texts[digest] = text
        entry = {"id": license["id"], "text": digest}
        for user in license["used_by"]:
            krate = user["crate"]
            licenses = packages[(krate["name"], krate["version"])]["licenses"]
            if entry not in licenses:
                licenses.append(entry)
    missing = [f"{name} {version}" for (name, version), p in packages.items() if not p["licenses"]]
    if missing:
        sys.exit(f"no license text for: {', '.join(missing)}")
    for package in packages.values():
        ids = {}
        for entry in package["licenses"]:
            ids.setdefault(entry["text"], []).append(entry["id"])
        package["licenses"] = sorted(
            ({"id": " AND ".join(sorted(set(names))), "text": text} for text, names in ids.items()),
            key=lambda entry: (entry["id"], entry["text"]),
        )
    return [packages[key] for key in sorted(packages)], texts


def render(packages, texts):
    def line(value):
        return json.dumps(value, ensure_ascii=False, separators=(",", ":"))

    rows = ",\n".join(line(package) for package in packages)
    entries = ",\n".join(f"{line(key)}:{line(texts[key])}" for key in sorted(texts))
    return f'{{"packages":[\n{rows}\n],\n"texts":{{\n{entries}\n}}}}\n'


def main():
    parser = argparse.ArgumentParser(
        description="Write the licenses of the Rust crates of the clients with cargo-about."
    )
    parser.add_argument("--check", action="store_true", help="only fail when a file is not current")
    args = parser.parse_args()
    stale = []
    for manifest, target, output in CLIENTS:
        content = render(*convert(about(manifest, target)))
        path = ROOT / output
        current = path.read_text() if path.exists() else None
        if content == current:
            continue
        if args.check:
            stale.append(output)
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content)
            print(f"wrote {output}")
    if stale:
        sys.exit(f"not current, run scripts/licenses/generate.py: {', '.join(stale)}")


if __name__ == "__main__":
    main()
