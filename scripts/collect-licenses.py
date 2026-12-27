"""Collect pinned dependency notices for the Linux, macOS and Windows builds."""

import hashlib
import json
import subprocess
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGETS = ("aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc")
UPSTREAM = {
    "include_dir": ("Michael-F-Bryan/include_dir", "LICENSE"),
    "include_dir_macros": ("Michael-F-Bryan/include_dir", "LICENSE"),
    "objc2-core-foundation": ("madsmtm/objc2", "LICENSE.md"),
    "objc2-io-kit": ("madsmtm/objc2", "LICENSE.md"),
}


def notice_files(package):
    root = Path(package["manifest_path"]).parent
    files = sorted(
        p
        for p in root.iterdir()
        if p.is_file()
        and any(word in p.name.lower() for word in ("license", "copying", "copyright", "notice"))
    )
    if package["license_file"]:
        declared = root / package["license_file"]
        if declared not in files:
            files.append(declared)
    records = [(p.name, p.read_text()) for p in files]
    if not records:
        repository, name = UPSTREAM[package["name"]]
        commit = json.loads((root / ".cargo_vcs_info.json").read_text())["git"]["sha1"]
        if len(commit) != 40 or not all(c in "0123456789abcdef" for c in commit):
            raise ValueError("crate source has no immutable revision")
        url = f"https://raw.githubusercontent.com/{repository}/{commit}/{name}"
        with urllib.request.urlopen(url, timeout=20) as response:
            text = response.read().decode()
        records.append((url, text))
    if package["name"] == "libsqlite3-sys":
        source = (root / "sqlite3/sqlite3.c").read_text()
        marker = source.index("The author disclaims copyright")
        start = source.rfind("/*", 0, marker)
        end = source.index("*/", marker) + 2
        records.append(("sqlite3/sqlite3.c copyright disclaimer", source[start:end]))
    return records


def main():
    toolchain = subprocess.check_output(["rustc", "--version"], text=True).strip()
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    std_notice = sysroot / "share/doc/rust/COPYRIGHT-library.html"
    if not std_notice.is_file():
        raise FileNotFoundError(
            "install the rust-docs component to regenerate standard-library notices"
        )
    packages = {}
    for target in TARGETS:
        metadata = json.loads(
            subprocess.check_output(
                [
                    "cargo",
                    "metadata",
                    "--locked",
                    "--format-version",
                    "1",
                    "--filter-platform",
                    target,
                ],
                cwd=ROOT,
            )
        )
        nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
        pending = [metadata["resolve"]["root"]]
        reached = set()
        while pending:
            node = pending.pop()
            if node in reached:
                continue
            reached.add(node)
            pending.extend(
                d["pkg"]
                for d in nodes[node]["deps"]
                if any(k["kind"] != "dev" for k in d["dep_kinds"])
            )
        packages.update(
            {p["id"]: p for p in metadata["packages"] if p["id"] in reached and p["source"]}
        )
    blocks = [
        "Baseline Profiler third-party notices\n\n"
        "This file covers the locked runtime and build dependency graphs for Linux x86-64, macOS arm64 and Windows x86-64, "
        "including optional dependencies retained by Cargo metadata, plus the Preact and Zod code in the viewer. "
        "Not every listed component is linked on every platform. Upstream notices are reproduced below.\n\n"
        "Regenerate with python3 scripts/collect-licenses.py after installing the locked web dependencies.\n"
        f"Toolchain: {toolchain}\n"
        "Rust standard-library notices accompany this file in RUST-STDLIB-NOTICES.html.\n"
        f"Cargo.lock SHA256 {hashlib.sha256((ROOT / 'Cargo.lock').read_bytes()).hexdigest()}\n"
    ]
    for package in sorted(packages.values(), key=lambda p: (p["name"], p["version"])):
        blocks.append(
            f"\n{'=' * 72}\n{package['name']} {package['version']}\n"
            f"Declared license: {package['license']}\nSource: {package['repository'] or package['source']}\n"
        )
        for name, body in notice_files(package):
            blocks.append(f"\n--- {name} ---\n{body.rstrip()}\n")
    for name in ("preact", "zod"):
        root = ROOT / "web/node_modules" / name
        package = json.loads((root / "package.json").read_text())
        blocks.append(
            f"\n{'=' * 72}\n{name} {package['version']}\n"
            f"Source: https://www.npmjs.com/package/{name}/v/{package['version']}\n\n"
            f"{(root / 'LICENSE').read_text().rstrip()}\n"
        )
    output = ROOT / "packaging/THIRD-PARTY-NOTICES.txt"
    output.write_text("".join(blocks))
    (ROOT / "packaging/RUST-STDLIB-NOTICES.html").write_bytes(std_notice.read_bytes())
    print(
        f"Collected {len(packages)} Rust dependencies and 2 viewer dependencies in {output.name}."
    )


if __name__ == "__main__":
    main()
