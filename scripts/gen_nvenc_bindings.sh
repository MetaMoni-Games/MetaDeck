#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
HEADER="reference/nv-codec-headers/include/ffnvcodec/nvEncodeAPI.h"
OUTPUT="crates/nvenc/src/bindings.rs"

export LIBCLANG_PATH="${LIBCLANG_PATH:-C:/Program Files/LLVM/bin}"

cd "${REPO_ROOT}"

RAW_ALLOW='#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals, dead_code, unused_imports, unnecessary_transmutes, unsafe_op_in_unsafe_fn, unpredictable_function_pointer_comparisons, clippy::all, clippy::pedantic, clippy::nursery)]'

TMP_RAW="$(mktemp)"
trap 'rm -f "${TMP_RAW}"' EXIT

bindgen "${HEADER}" \
  --generate types,vars \
  --allowlist-type '(_?NV_ENC.*|_?NV_ENCODE.*|_?NVENC.*|_?PNVENC.*|NV_ENC.*)' \
  --allowlist-var '(NV_ENC.*|NVENC.*|NV_MAX.*)' \
  --blocklist-var 'NV_ENC_.*_GUID' \
  --default-enum-style newtype \
  --with-derive-default \
  --with-derive-partialeq \
  --with-derive-eq \
  --with-derive-hash \
  --no-doc-comments \
  --clang-macro-fallback \
  --rust-target 1.85 \
  --rust-edition 2024 \
  --raw-line "${RAW_ALLOW}" \
  --output "${TMP_RAW}" \
  -- -target x86_64-pc-windows-msvc

python -I - "${HEADER}" "${TMP_RAW}" "${OUTPUT}" <<'PY'
import re
import sys

header_path, raw_path, out_path = sys.argv[1], sys.argv[2], sys.argv[3]

with open(header_path, "r", encoding="utf-8") as handle:
    header = handle.read()

hex_value = r"0x[0-9a-fA-F]+"
pattern = re.compile(
    r"static\s+const\s+GUID\s+(?P<name>[A-Za-z0-9_]+)\s*=\s*"
    r"\{\s*(?P<d1>" + hex_value + r")\s*,\s*(?P<d2>" + hex_value + r")\s*,\s*(?P<d3>" + hex_value + r")\s*,\s*"
    r"\{\s*(?P<d4>" + hex_value + r"(?:\s*,\s*" + hex_value + r"){7})\s*\}\s*\}\s*;"
)

guids = []
for match in pattern.finditer(header):
    bytes_text = ", ".join(part.strip() for part in match.group("d4").split(","))
    guids.append(
        "pub const {name}: GUID = GUID {{\n"
        "    Data1: {d1},\n"
        "    Data2: {d2},\n"
        "    Data3: {d3},\n"
        "    Data4: [{d4}],\n"
        "}};\n".format(
            name=match.group("name"),
            d1=match.group("d1"),
            d2=match.group("d2"),
            d3=match.group("d3"),
            d4=bytes_text,
        )
    )

declared = len(re.findall(r"static\s+const\s+GUID\s", header))
if declared != len(guids):
    sys.exit("GUID declarations in header: %d, extracted: %d" % (declared, len(guids)))

with open(raw_path, "r", encoding="utf-8") as handle:
    raw = handle.read()

with open(out_path, "w", encoding="utf-8", newline="\n") as handle:
    handle.write(raw)
    handle.write("\n// GUID constants extracted from the static const GUID declarations of " + header_path + "\n")
    handle.write("\n".join(guids))

print("extracted %d GUID constants" % len(guids))
PY

rustfmt --edition 2024 --config-path "${REPO_ROOT}" "${OUTPUT}"
echo "generated ${OUTPUT}"
