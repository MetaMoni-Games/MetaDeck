import os
import re
import subprocess
import sys

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
HEADER_ROOT = os.path.join(REPO_ROOT, "reference", "amf", "amf", "public", "include")
FFMPEG_PIXFMT = os.path.join(REPO_ROOT, "reference", "ffmpeg-amf", "libavutil", "pixfmt.h")
OUTPUT = os.path.join(REPO_ROOT, "crates", "amf", "src", "constants.rs")

HEADERS = [
    "core/Version.h",
    "core/Factory.h",
    "core/Result.h",
    "core/Data.h",
    "core/Surface.h",
    "core/Trace.h",
    "core/Variant.h",
    "core/Interface.h",
    "core/Buffer.h",
    "components/ColorSpace.h",
    "components/PreAnalysis.h",
    "components/VideoEncoderVCE.h",
    "components/VideoEncoderHEVC.h",
    "components/VideoEncoderAV1.h",
]

STRINGS = [
    "AMF_DLL_NAME",
    "AMF_TRACE_WRITER_CONSOLE",
    "AMF_TRACE_WRITER_DEBUG_OUTPUT",
    "AMFVideoEncoderVCE_AVC",
    "AMFVideoEncoder_HEVC",
    "AMFVideoEncoder_AV1",
    "AMF_PA_LOOKAHEAD_BUFFER_DEPTH",
    "AMF_VIDEO_ENCODER_USAGE",
    "AMF_VIDEO_ENCODER_FRAMESIZE",
    "AMF_VIDEO_ENCODER_FRAMERATE",
    "AMF_VIDEO_ENCODER_PROFILE",
    "AMF_VIDEO_ENCODER_PROFILE_LEVEL",
    "AMF_VIDEO_ENCODER_MAX_NUM_REFRAMES",
    "AMF_VIDEO_ENCODER_OUTPUT_COLOR_PROFILE",
    "AMF_VIDEO_ENCODER_OUTPUT_FULL_RANGE_COLOR",
    "AMF_VIDEO_ENCODER_COLOR_BIT_DEPTH",
    "AMF_VIDEO_ENCODER_OUTPUT_TRANSFER_CHARACTERISTIC",
    "AMF_VIDEO_ENCODER_OUTPUT_COLOR_PRIMARIES",
    "AMF_VIDEO_ENCODER_PREENCODE_ENABLE",
    "AMF_VIDEO_ENCODER_QUALITY_PRESET",
    "AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD",
    "AMF_VIDEO_ENCODER_VBV_BUFFER_SIZE",
    "AMF_VIDEO_ENCODER_MAX_AU_SIZE",
    "AMF_VIDEO_ENCODER_TARGET_BITRATE",
    "AMF_VIDEO_ENCODER_PEAK_BITRATE",
    "AMF_VIDEO_ENCODER_LOWLATENCY_MODE",
    "AMF_VIDEO_ENCODER_PRE_ANALYSIS_ENABLE",
    "AMF_VIDEO_ENCODER_ADAPTIVE_MINIGOP",
    "AMF_VIDEO_ENCODER_CAP_BFRAMES",
    "AMF_VIDEO_ENCODER_MAX_CONSECUTIVE_BPICTURES",
    "AMF_VIDEO_ENCODER_B_PIC_PATTERN",
    "AMF_VIDEO_ENCODER_B_PIC_DELTA_QP",
    "AMF_VIDEO_ENCODER_B_REFERENCE_ENABLE",
    "AMF_VIDEO_ENCODER_REF_B_PIC_DELTA_QP",
    "AMF_VIDEO_ENCODER_ENABLE_VBAQ",
    "AMF_VIDEO_ENCODER_QUERY_TIMEOUT",
    "AMF_VIDEO_ENCODER_ENFORCE_HRD",
    "AMF_VIDEO_ENCODER_FILLER_DATA_ENABLE",
    "AMF_VIDEO_ENCODER_RATE_CONTROL_SKIP_FRAME_ENABLE",
    "AMF_VIDEO_ENCODER_DE_BLOCKING_FILTER",
    "AMF_VIDEO_ENCODER_MIN_QP",
    "AMF_VIDEO_ENCODER_MAX_QP",
    "AMF_VIDEO_ENCODER_IDR_PERIOD",
    "AMF_VIDEO_ENCODER_SLICES_PER_FRAME",
    "AMF_VIDEO_ENCODER_CABAC_ENABLE",
    "AMF_VIDEO_ENCODER_EXTRADATA",
    "AMF_VIDEO_ENCODER_INPUT_HDR_METADATA",
    "AMF_VIDEO_ENCODER_STATISTICS_FEEDBACK",
    "AMF_VIDEO_ENCODER_INSERT_AUD",
    "AMF_VIDEO_ENCODER_INSERT_SPS",
    "AMF_VIDEO_ENCODER_INSERT_PPS",
    "AMF_VIDEO_ENCODER_FORCE_PICTURE_TYPE",
    "AMF_VIDEO_ENCODER_OUTPUT_DATA_TYPE",
    "AMF_VIDEO_ENCODER_HEVC_USAGE",
    "AMF_VIDEO_ENCODER_HEVC_FRAMESIZE",
    "AMF_VIDEO_ENCODER_HEVC_FRAMERATE",
    "AMF_VIDEO_ENCODER_HEVC_PROFILE",
    "AMF_VIDEO_ENCODER_HEVC_PROFILE_LEVEL",
    "AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET",
    "AMF_VIDEO_ENCODER_HEVC_MAX_NUM_REFRAMES",
    "AMF_VIDEO_ENCODER_HEVC_COLOR_BIT_DEPTH",
    "AMF_VIDEO_ENCODER_HEVC_OUTPUT_COLOR_PROFILE",
    "AMF_VIDEO_ENCODER_HEVC_OUTPUT_FULL_RANGE_COLOR",
    "AMF_VIDEO_ENCODER_HEVC_OUTPUT_TRANSFER_CHARACTERISTIC",
    "AMF_VIDEO_ENCODER_HEVC_OUTPUT_COLOR_PRIMARIES",
    "AMF_VIDEO_ENCODER_HEVC_NUM_GOPS_PER_IDR",
    "AMF_VIDEO_ENCODER_HEVC_GOP_SIZE",
    "AMF_VIDEO_ENCODER_HEVC_SLICES_PER_FRAME",
    "AMF_VIDEO_ENCODER_HEVC_DE_BLOCKING_FILTER_DISABLE",
    "AMF_VIDEO_ENCODER_HEVC_HEADER_INSERTION_MODE",
    "AMF_VIDEO_ENCODER_HEVC_PREENCODE_ENABLE",
    "AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD",
    "AMF_VIDEO_ENCODER_HEVC_VBV_BUFFER_SIZE",
    "AMF_VIDEO_ENCODER_HEVC_ENABLE_VBAQ",
    "AMF_VIDEO_ENCODER_HEVC_ENFORCE_HRD",
    "AMF_VIDEO_ENCODER_HEVC_FILLER_DATA_ENABLE",
    "AMF_VIDEO_ENCODER_HEVC_TARGET_BITRATE",
    "AMF_VIDEO_ENCODER_HEVC_PEAK_BITRATE",
    "AMF_VIDEO_ENCODER_HEVC_LOWLATENCY_MODE",
    "AMF_VIDEO_ENCODER_HEVC_PRE_ANALYSIS_ENABLE",
    "AMF_VIDEO_ENCODER_HEVC_QUERY_TIMEOUT",
    "AMF_VIDEO_ENCODER_HEVC_MAX_AU_SIZE",
    "AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_SKIP_FRAME_ENABLE",
    "AMF_VIDEO_ENCODER_HEVC_EXTRADATA",
    "AMF_VIDEO_ENCODER_HEVC_INPUT_HDR_METADATA",
    "AMF_VIDEO_ENCODER_HEVC_STATISTICS_FEEDBACK",
    "AMF_VIDEO_ENCODER_HEVC_INSERT_AUD",
    "AMF_VIDEO_ENCODER_HEVC_INSERT_HEADER",
    "AMF_VIDEO_ENCODER_HEVC_FORCE_PICTURE_TYPE",
    "AMF_VIDEO_ENCODER_HEVC_OUTPUT_DATA_TYPE",
    "AMF_VIDEO_ENCODER_AV1_USAGE",
    "AMF_VIDEO_ENCODER_AV1_FRAMESIZE",
    "AMF_VIDEO_ENCODER_AV1_FRAMERATE",
    "AMF_VIDEO_ENCODER_AV1_PROFILE",
    "AMF_VIDEO_ENCODER_AV1_COLOR_BIT_DEPTH",
    "AMF_VIDEO_ENCODER_AV1_OUTPUT_COLOR_PROFILE",
    "AMF_VIDEO_ENCODER_AV1_OUTPUT_FULL_RANGE_COLOR",
    "AMF_VIDEO_ENCODER_AV1_OUTPUT_TRANSFER_CHARACTERISTIC",
    "AMF_VIDEO_ENCODER_AV1_OUTPUT_COLOR_PRIMARIES",
    "AMF_VIDEO_ENCODER_AV1_LEVEL",
    "AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET",
    "AMF_VIDEO_ENCODER_AV1_MAX_NUM_REFRAMES",
    "AMF_VIDEO_ENCODER_AV1_GOP_SIZE",
    "AMF_VIDEO_ENCODER_AV1_HEADER_INSERTION_MODE",
    "AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_PREENCODE",
    "AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD",
    "AMF_VIDEO_ENCODER_AV1_VBV_BUFFER_SIZE",
    "AMF_VIDEO_ENCODER_AV1_ENFORCE_HRD",
    "AMF_VIDEO_ENCODER_AV1_FILLER_DATA",
    "AMF_VIDEO_ENCODER_AV1_TARGET_BITRATE",
    "AMF_VIDEO_ENCODER_AV1_PEAK_BITRATE",
    "AMF_VIDEO_ENCODER_AV1_ALIGNMENT_MODE",
    "AMF_VIDEO_ENCODER_AV1_ENCODING_LATENCY_MODE",
    "AMF_VIDEO_ENCODER_AV1_PRE_ANALYSIS_ENABLE",
    "AMF_VIDEO_ENCODER_AV1_ADAPTIVE_MINIGOP",
    "AMF_VIDEO_ENCODER_AV1_CAP_BFRAMES",
    "AMF_VIDEO_ENCODER_AV1_MAX_CONSECUTIVE_BPICTURES",
    "AMF_VIDEO_ENCODER_AV1_B_PIC_PATTERN",
    "AMF_VIDEO_ENCODER_AV1_QUERY_TIMEOUT",
    "AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_SKIP_FRAME",
    "AMF_VIDEO_ENCODER_AV1_EXTRA_DATA",
    "AMF_VIDEO_ENCODER_AV1_INPUT_HDR_METADATA",
    "AMF_VIDEO_ENCODER_AV1_STATISTICS_FEEDBACK",
    "AMF_VIDEO_ENCODER_AV1_FORCE_INSERT_SEQUENCE_HEADER",
    "AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE",
    "AMF_VIDEO_ENCODER_AV1_OUTPUT_FRAME_TYPE",
]

NARROW_STRINGS = [
    "AMF_DLL_NAMEA",
    "AMF_INIT_FUNCTION_NAME",
    "AMF_QUERY_VERSION_FUNCTION_NAME",
]

INTEGERS = [
    "AMF_VERSION_MAJOR",
    "AMF_VERSION_MINOR",
    "AMF_VERSION_RELEASE",
    "AMF_VERSION_BUILD_NUM",
    "AMF_TRACE_ERROR",
    "AMF_TRACE_WARNING",
    "AMF_TRACE_INFO",
    "AMF_TRACE_DEBUG",
    "AMF_TRACE_TRACE",
    "AMF_MEMORY_HOST",
    "AMF_MEMORY_DX11",
    "AMF_DX11_1",
    "AMF_SURFACE_UNKNOWN",
    "AMF_SURFACE_NV12",
    "AMF_SURFACE_P010",
    "AMF_VARIANT_EMPTY",
    "AMF_VARIANT_BOOL",
    "AMF_VARIANT_INT64",
    "AMF_VARIANT_SIZE",
    "AMF_VARIANT_RATE",
    "AMF_VARIANT_INTERFACE",
    "AMF_COLOR_BIT_DEPTH_UNDEFINED",
    "AMF_COLOR_BIT_DEPTH_8",
    "AMF_COLOR_BIT_DEPTH_10",
    "AMF_VIDEO_CONVERTER_COLOR_PROFILE_UNKNOWN",
    "AMF_VIDEO_CONVERTER_COLOR_PROFILE_601",
    "AMF_VIDEO_CONVERTER_COLOR_PROFILE_709",
    "AMF_VIDEO_CONVERTER_COLOR_PROFILE_2020",
    "AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_601",
    "AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_709",
    "AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_2020",
    "AMF_VIDEO_ENCODER_USAGE_TRANSCODING",
    "AMF_VIDEO_ENCODER_USAGE_ULTRA_LOW_LATENCY",
    "AMF_VIDEO_ENCODER_USAGE_LOW_LATENCY",
    "AMF_VIDEO_ENCODER_USAGE_WEBCAM",
    "AMF_VIDEO_ENCODER_USAGE_LOW_LATENCY_HIGH_QUALITY",
    "AMF_VIDEO_ENCODER_PROFILE_HIGH",
    "AMF_VIDEO_ENCODER_PROFILE_CONSTRAINED_BASELINE",
    "AMF_VIDEO_ENCODER_QUALITY_PRESET_BALANCED",
    "AMF_VIDEO_ENCODER_QUALITY_PRESET_SPEED",
    "AMF_VIDEO_ENCODER_QUALITY_PRESET_QUALITY",
    "AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_UNKNOWN",
    "AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CONSTANT_QP",
    "AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CBR",
    "AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR",
    "AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR",
    "AMF_VIDEO_ENCODER_PREENCODE_DISABLED",
    "AMF_VIDEO_ENCODER_UNDEFINED",
    "AMF_VIDEO_ENCODER_CABAC",
    "AMF_VIDEO_ENCODER_CALV",
    "AMF_VIDEO_ENCODER_PICTURE_TYPE_IDR",
    "AMF_VIDEO_ENCODER_PICTURE_TYPE_I",
    "AMF_VIDEO_ENCODER_OUTPUT_DATA_TYPE_IDR",
    "AMF_VIDEO_ENCODER_HEVC_USAGE_TRANSCODING",
    "AMF_VIDEO_ENCODER_HEVC_USAGE_ULTRA_LOW_LATENCY",
    "AMF_VIDEO_ENCODER_HEVC_USAGE_LOW_LATENCY",
    "AMF_VIDEO_ENCODER_HEVC_USAGE_WEBCAM",
    "AMF_VIDEO_ENCODER_HEVC_USAGE_LOW_LATENCY_HIGH_QUALITY",
    "AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN",
    "AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN_10",
    "AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_BALANCED",
    "AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_SPEED",
    "AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_QUALITY",
    "AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_UNKNOWN",
    "AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CONSTANT_QP",
    "AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CBR",
    "AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR",
    "AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR",
    "AMF_VIDEO_ENCODER_HEVC_HEADER_INSERTION_MODE_IDR_ALIGNED",
    "AMF_VIDEO_ENCODER_HEVC_PICTURE_TYPE_IDR",
    "AMF_VIDEO_ENCODER_HEVC_PICTURE_TYPE_I",
    "AMF_VIDEO_ENCODER_HEVC_OUTPUT_DATA_TYPE_IDR",
    "AMF_LEVEL_5_1",
    "AMF_LEVEL_5_2",
    "AMF_VIDEO_ENCODER_AV1_USAGE_TRANSCODING",
    "AMF_VIDEO_ENCODER_AV1_USAGE_ULTRA_LOW_LATENCY",
    "AMF_VIDEO_ENCODER_AV1_USAGE_LOW_LATENCY",
    "AMF_VIDEO_ENCODER_AV1_USAGE_WEBCAM",
    "AMF_VIDEO_ENCODER_AV1_USAGE_LOW_LATENCY_HIGH_QUALITY",
    "AMF_VIDEO_ENCODER_AV1_PROFILE_MAIN",
    "AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_BALANCED",
    "AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_SPEED",
    "AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_QUALITY",
    "AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_UNKNOWN",
    "AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CONSTANT_QP",
    "AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CBR",
    "AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR",
    "AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR",
    "AMF_VIDEO_ENCODER_AV1_ALIGNMENT_MODE_NO_RESTRICTIONS",
    "AMF_VIDEO_ENCODER_AV1_ENCODING_LATENCY_MODE_LOWEST_LATENCY",
    "AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE_KEY",
    "AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE_INTRA_ONLY",
    "AMF_VIDEO_ENCODER_AV1_OUTPUT_FRAME_TYPE_KEY",
]

GUIDS = ["AMFInterface", "AMFBuffer"]

AVCOL = [
    "AVCOL_PRI_BT709",
    "AVCOL_PRI_UNSPECIFIED",
    "AVCOL_PRI_SMPTE170M",
    "AVCOL_PRI_BT2020",
    "AVCOL_TRC_BT709",
    "AVCOL_TRC_UNSPECIFIED",
    "AVCOL_TRC_SMPTE170M",
    "AVCOL_TRC_BT2020_10",
    "AVCOL_TRC_SMPTE2084",
    "AVCOL_SPC_BT709",
    "AVCOL_SPC_SMPTE170M",
    "AVCOL_SPC_BT2020_NCL",
    "AVCOL_RANGE_MPEG",
    "AVCOL_RANGE_JPEG",
]

RESULT_ENUM = "AMF_RESULT"


def strip_comments(text):
    text = re.sub(r"/\*.*?\*/", " ", text, flags=re.S)
    return re.sub(r"//[^\n]*", "", text)


def parse_int(expr, known):
    expr = expr.strip()
    if re.fullmatch(r"-?0[xX][0-9a-fA-F]+[uUlL]*", expr):
        return int(expr.rstrip("uUlL"), 16)
    if re.fullmatch(r"-?\d+[uUlL]*", expr):
        return int(expr.rstrip("uUlL"))
    if expr in known:
        return known[expr]
    match = re.fullmatch(r"\(?\s*(\w+)\s*([+-])\s*(\w+)\s*\)?", expr)
    if match:
        left = parse_int(match.group(1), known)
        right = parse_int(match.group(3), known)
        if left is not None and right is not None:
            return left + right if match.group(2) == "+" else left - right
    return None


def collect(texts):
    strings = {}
    narrow = {}
    integers = {}
    enums = {}
    guids = {}
    unevaluated = set()
    for text in texts:
        for match in re.finditer(r"#define\s+(\w+)\s+L\"([^\"]*)\"", text):
            strings.setdefault(match.group(1), match.group(2))
        for match in re.finditer(r"#define\s+(\w+)\s+\"([^\"]*)\"", text):
            narrow.setdefault(match.group(1), match.group(2))
        for match in re.finditer(r"#define\s+(\w+)\s+(-?(?:0[xX][0-9a-fA-F]+|\d+))[uUlL]*\s*(?://[^\n]*)?$", text, re.M):
            integers.setdefault(match.group(1), int(match.group(2), 0))
        for match in re.finditer(r"AMF_DECLARE_IID\(\s*(\w+)\s*,([^)]*)\)", text):
            parts = [part.strip() for part in match.group(2).split(",")]
            if len(parts) == 11 and all(re.fullmatch(r"0[xX][0-9a-fA-F]+|\d+", part) for part in parts):
                guids.setdefault(match.group(1), [int(part, 0) for part in parts])
    for text in texts:
        clean = strip_comments(text)
        for match in re.finditer(r"enum\s+(\w+)\s*\{(.*?)\}", clean, re.S):
            name = match.group(1)
            members = []
            current = -1
            for entry in match.group(2).split(","):
                entry = re.sub(r"^\s*#[^\n]*$", "", entry, flags=re.M).strip()
                if not entry:
                    continue
                if "=" in entry:
                    member, expr = entry.split("=", 1)
                    current = parse_int(expr, integers)
                elif current is not None:
                    member = entry
                    current += 1
                else:
                    member = entry
                member = member.strip()
                if not re.fullmatch(r"\w+", member):
                    sys.exit("unexpected enum member text %r in %s" % (member, name))
                if current is None:
                    unevaluated.add(member)
                    continue
                integers.setdefault(member, current)
                members.append((member, current))
            enums.setdefault(name, members)
    for name in INTEGERS:
        if name not in integers and name in unevaluated:
            sys.exit("cannot evaluate the value of " + name)
    return strings, narrow, integers, enums, guids


def main():
    texts = []
    for header in HEADERS:
        with open(os.path.join(HEADER_ROOT, header), "r", encoding="utf-8", errors="strict") as handle:
            texts.append(handle.read())
    strings, narrow, integers, enums, guids = collect(texts)

    lines = ["use windows::core::{PCSTR, PCWSTR, s, w};", "", "use crate::ffi::AmfGuid;", ""]
    for name in STRINGS:
        if name not in strings:
            sys.exit("string constant not found: " + name)
        lines.append('pub const %s: PCWSTR = w!("%s");' % (name, strings[name]))
    lines.append("")
    for name in NARROW_STRINGS:
        if name not in narrow:
            sys.exit("narrow string constant not found: " + name)
        lines.append('pub const %s: &str = "%s";' % (name, narrow[name]))
        lines.append('pub const %s_PCSTR: PCSTR = s!("%s");' % (name, narrow[name]))
    lines.append("")
    for name in INTEGERS:
        if name not in integers:
            sys.exit("integer constant not found: " + name)
        lines.append("pub const %s: i64 = %d;" % (name, integers[name]))
    lines.append("")
    with open(FFMPEG_PIXFMT, "r", encoding="utf-8") as handle:
        _, _, ffmpeg_integers, _, _ = collect([handle.read()])
    for name in AVCOL:
        if name not in ffmpeg_integers:
            sys.exit("FFmpeg constant not found: " + name)
        lines.append("pub const %s: i64 = %d;" % (name, ffmpeg_integers[name]))
    lines.append("")
    for name in GUIDS:
        if name not in guids:
            sys.exit("GUID not found: " + name)
        parts = guids[name]
        lines.append(
            "pub const IID_%s: AmfGuid = AmfGuid {\n    data1: 0x%08x,\n    data2: 0x%04x,\n    data3: 0x%04x,\n    data4: [%s],\n};"
            % (name, parts[0], parts[1], parts[2], ", ".join("0x%02x" % part for part in parts[3:]))
        )
    lines.append("")
    results = enums.get(RESULT_ENUM)
    if not results:
        sys.exit("enum not found: " + RESULT_ENUM)
    for member, value in results:
        lines.append("pub const %s: i32 = %d;" % (member, value))
    lines.append("")
    lines.append("pub fn result_name(result: i32) -> Option<&'static str> {")
    lines.append("    match result {")
    for member, value in results:
        lines.append('        %d => Some("%s"),' % (value, member))
    lines.append("        _ => None,")
    lines.append("    }")
    lines.append("}")

    with open(OUTPUT, "w", encoding="utf-8", newline="\n") as handle:
        handle.write("#![allow(dead_code, non_upper_case_globals)]\n\n")
        handle.write("\n".join(lines) + "\n")
    subprocess.run(["rustfmt", "--edition", "2024", "--config-path", REPO_ROOT, OUTPUT], check=True)
    print("generated %s: %d strings, %d integers, %d GUIDs, %d results" % (OUTPUT, len(STRINGS), len(INTEGERS), len(GUIDS), len(results)))


if __name__ == "__main__":
    main()
