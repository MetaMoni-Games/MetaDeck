"""Writes licenses/crates.md: the licence texts of the crates compiled into meta-deck-host.

Run from anywhere:
  python -I scripts/crate_licenses.py

Needs cargo-about (cargo install cargo-about). The accepted licences are in about.toml; a crate
that offers none of them makes cargo-about fail. The Opus licence is copied from the audiopus_sys
crate that Cargo.lock names, out of the local cargo registry.
"""

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEMPLATE = "scripts/crate_licenses.hbs"
OUTPUT = ROOT / "licenses" / "crates.md"
OPUS_CRATE = "audiopus_sys"
OPUS_LICENSE = Path("opus") / "COPYING"
OPUS_MARK = "OPUS_LICENSE_TEXT"


def opus_license() -> str:
    metadata = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    found = [
        package
        for package in json.loads(metadata.stdout)["packages"]
        if package["name"] == OPUS_CRATE
    ]
    if len(found) != 1:
        raise SystemExit(f"expected one {OPUS_CRATE} package, found {len(found)}")
    path = Path(found[0]["manifest_path"]).parent / OPUS_LICENSE
    return path.read_text(encoding="utf-8").strip()


def main() -> None:
    subprocess.run(
        [
            "cargo",
            "about",
            "generate",
            "--locked",
            "--manifest-path",
            "host/Cargo.toml",
            TEMPLATE,
            "--output-file",
            str(OUTPUT),
        ],
        cwd=ROOT,
        check=True,
    )
    generated = OUTPUT.read_text(encoding="utf-8")
    if generated.count(OPUS_MARK) != 1:
        raise SystemExit(f"{TEMPLATE} must hold {OPUS_MARK} exactly once")
    OUTPUT.write_text(generated.replace(OPUS_MARK, opus_license()), encoding="utf-8", newline="\n")
    print(OUTPUT)


if __name__ == "__main__":
    sys.exit(main())
