# meta-deck-amf - open items

## Open
- TODO[port] SPS/VPS rewrite when an AMF driver writes no VUI (`cbs::make_sps_h264/hevc`, `avcodec_encode_session_t::inject`
  and `replacements`): needs FFmpeg's CBS, not in `reference/`. On the Radeon 890M the SPS carries VUI (measured), so the
  probe never asks for it; another GPU/driver that drops VUI logs `amdvce: h264 missing sps->vui parameters` and streams
  without the rewrite (colours may be read as limited-range BT.601 by the client).
- TODO[port] Teardown can wait forever like FFmpeg: `Drain` then `QueryOutput` until `AMF_EOF` with no limit, on the encode
  thread (amdvce has no `ASYNC_TEARDOWN` in Sunshine). Watch for a hang at stream end or reinit on AMD.
- TODO[measure] HDR path (P010 + `InHDRMetadata`) on a real HDR display: the handheld's panel is SDR (270 nits).
- TODO[measure] RX 7800M (the handheld's eGPU, no display attached): capture runs on the 890M that owns the panel, so the 7800M is
  never used for encoding; with a display on the eGPU the probe picks the adapter of that output.
