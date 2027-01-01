"""Generate the cross-platform Cargo inventory from locked local sources."""
import argparse
import json
from pathlib import Path
import subprocess

args = argparse.ArgumentParser()
args.add_argument("--check", action="store_true")
args.add_argument("--config", help="optional Cargo config file")
opts = args.parse_args()
cargo = ["cargo"] + (["--config", opts.config] if opts.config else [])
metadata = json.loads(subprocess.check_output(
    cargo + ["metadata", "--format-version", "1", "--locked", "--offline"]
))
packages = sorted((p for p in metadata["packages"] if p["id"] != metadata["resolve"]["root"]),
                  key=lambda p: (p["name"], p["version"]))
paths = {p["name"]: Path(p["manifest_path"]).parent for p in packages}
texts = {}
rows = []
egui = {"egui", "egui-winit", "eframe", "egui_glow", "ecolor", "emath", "epaint"}
for p in packages:
    name, version, license_id = p["name"], p["version"], p["license"]
    if not license_id:
        raise ValueError(f"Review missing license for {name}")
    root = Path(p["manifest_path"]).parent
    files = [(f.name, f) for f in root.iterdir() if f.is_file() and
             f.name.lower().startswith(("license", "licence", "copying", "notice"))]
    if name in egui:
        files.extend((f.name, f) for f in Path("vendor").glob("LICENSE-*"))
    if name == "epaint":
        files.extend(("fonts/" + f.name, f) for f in (root / "fonts").glob("*.txt"))
    if not files and "Apache-2.0" in license_id:
        files.append(("Apache-2.0 reference", Path("vendor/LICENSE-APACHE")))
    if not files and license_id == "BSL-1.0":
        files.append(("BSL-1.0 reference", paths["error-code"] / "LICENSE"))
    if not files and license_id == "MIT":
        authors = ", ".join(a.split("<")[0].strip() for a in p["authors"])
        source = p["repository"] or f"https://crates.io/crates/{name}/{version}"
        body = Path("LICENSE").read_text(encoding="utf8").split("Permission is hereby", 1)[1]
        msg = (f"MIT declared by {name} {version}\nUpstream: {source}\n"
               f"Cargo authors: {authors or 'see upstream'}\n"
               "No standalone notice in crate. Verify attribution upstream before distribution.\n\n"
               "Permission is hereby" + body)
        files.append(("MIT reference", None))
    if not files:
        raise ValueError(f"Review missing text for {name}")
    refs = []
    for label, f in sorted(files):
        content = f.read_text(encoding="utf-8-sig") if f else msg
        content = "\n".join(line.rstrip() for line in content.strip().splitlines())
        group = texts.setdefault(content, (len(texts) + 1, []))
        group[1].append(f"{name} {version} ({label})")
        refs.append(str(group[0]))
    rows.append(f"| {name} | {version} | {license_id} | {', '.join(refs)} |")

intro = """# Third-party notices

This inventory covers the full Cargo.lock dependency graph, including build tools
and target-specific packages. A given binary uses a subset. Numbers refer to
sections in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).

Local changes to egui and egui-winit are documented in [vendor/PATCHES.md](vendor/PATCHES.md).
The epaint entries include licenses for Hack, Ubuntu, Noto Emoji and emoji icons.
Entries marked reference supply shared license text when an archive omits a
standalone file. Review the upstream attribution for those packages before
distributing binaries. Cargo author metadata is informational.

Run `cargo fetch --locked` then `python scripts/notices.py` from the repository root.
Review changes to licenses, assets and bundled notices before release.

| Package | Version | Declared license | Text IDs |
| --- | --- | --- | --- |"""
sections = [f"[{idx}]\n" + "\n".join(items) + "\n\n" + text
            for text, (idx, items) in texts.items()]
for path, content in [
    ("THIRD_PARTY_NOTICES.md", "\n".join([intro, *rows])),
    ("THIRD_PARTY_LICENSES.txt", "\n\n".join(sections)),
]:
    dest = Path(path)
    if opts.check:
        if dest.read_text(encoding="utf8") != content + "\n":
            raise SystemExit(f"Regenerate {path} with scripts/notices.py")
    else:
        dest.write_bytes((content + "\n").encode())
print(f"{len(rows)} packages, {len(texts)} license texts")
