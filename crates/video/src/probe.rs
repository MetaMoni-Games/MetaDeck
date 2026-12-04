use tracing::{debug, error, info, warn};

use meta_deck_nvenc::Codec;

use crate::capabilities::EncoderCapabilities;
use crate::encoder_kind::EncoderKind;
use crate::flags::{CodecFlag, CodecFlags};
use crate::settings::ClientConfig;

pub const VUI_PARAMS: i32 = 0x01;

const PROBE_WIDTH: i32 = 1920;
const PROBE_HEIGHT: i32 = 1080;
const PROBE_FRAMERATE: i32 = 60;
const PROBE_FRAMERATE_X100: i32 = 6000;
const PROBE_BITRATE: i32 = 1000;
const PROBE_SLICES_PER_FRAME: i32 = 1;

pub trait ProbeBackend {
    fn reset_display(&mut self, config: &ClientConfig) -> bool;
    fn is_codec_supported(&mut self, codec_name: &str, config: &ClientConfig) -> bool;
    fn validate_config(&mut self, config: &ClientConfig) -> i32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbedCodecs {
    pub h264: CodecFlags,
    pub hevc: CodecFlags,
    pub av1: CodecFlags,
}

fn probe_config(
    num_ref_frames: i32,
    encoder_csc_mode: i32,
    video_format: i32,
    dynamic_range: i32,
    chroma_sampling_type: i32,
) -> ClientConfig {
    ClientConfig {
        width: PROBE_WIDTH,
        height: PROBE_HEIGHT,
        framerate: PROBE_FRAMERATE,
        framerate_x100: PROBE_FRAMERATE_X100,
        bitrate: PROBE_BITRATE,
        slices_per_frame: PROBE_SLICES_PER_FRAME,
        num_ref_frames,
        encoder_csc_mode,
        video_format,
        dynamic_range,
        chroma_sampling_type,
        enable_intra_refresh: 0,
    }
}

struct FailureLog {
    armed: bool,
    encoder: &'static str,
}

impl FailureLog {
    fn disable(&mut self) {
        self.armed = false;
    }
}

impl Drop for FailureLog {
    fn drop(&mut self) {
        if self.armed {
            info!("Encoder [{}] failed", self.encoder);
        }
    }
}

fn has_vui(result: i32) -> bool {
    result & VUI_PARAMS != 0
}

struct CodecProbe<'a> {
    name: &'a str,
    video_format: i32,
    tested: bool,
}

fn probe_codec<B: ProbeBackend>(
    backend: &mut B,
    flags: &mut CodecFlags,
    probe: &CodecProbe<'_>,
    max_ref_h264: i32,
    max_ref_config: &mut ClientConfig,
    autoselect_config: &mut ClientConfig,
) {
    if !probe.tested {
        flags.reset();
        return;
    }
    max_ref_config.video_format = probe.video_format;
    autoselect_config.video_format = probe.video_format;

    if !backend.is_codec_supported(probe.name, autoselect_config) {
        info!("Encoder [{}] is not supported on this GPU", probe.name);
        flags.reset();
        return;
    }

    let max_ref = backend.validate_config(max_ref_config);
    let autoselect = if max_ref >= 0 || max_ref_h264 >= 0 {
        max_ref
    } else {
        backend.validate_config(autoselect_config)
    };

    flags.put(
        CodecFlag::VuiParameters,
        has_vui(max_ref) && has_vui(autoselect),
    );
    flags.put(CodecFlag::RefFramesRestrict, max_ref >= 0);
    flags.put(CodecFlag::Passed, max_ref >= 0 || autoselect >= 0);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExtraProbe {
    Yuv444,
    Yuv420Hdr,
    Yuv444Hdr,
}

fn probe_extra<B: ProbeBackend>(
    backend: &mut B,
    flags: &mut CodecFlags,
    encoder: EncoderKind,
    codec: Codec,
    kind: ExtraProbe,
) {
    let codec_name = encoder.codec_name(codec);
    let video_format = video_format_of(codec);
    let (config, target, needs_444_support) = match kind {
        ExtraProbe::Yuv444 => (
            probe_config(0, 1, video_format, 0, 1),
            CodecFlag::Yuv444,
            true,
        ),
        ExtraProbe::Yuv420Hdr => (
            probe_config(0, 3, video_format, 1, 0),
            CodecFlag::DynamicRange,
            false,
        ),
        ExtraProbe::Yuv444Hdr => (
            probe_config(0, 3, video_format, 1, 1),
            CodecFlag::DynamicRangeYuv444,
            true,
        ),
    };

    if !backend.reset_display(&config) {
        return;
    }
    if !flags.get(CodecFlag::Passed) {
        return;
    }

    let supported = (!needs_444_support || encoder.yuv444_support())
        && backend.is_codec_supported(codec_name, &config)
        && backend.validate_config(&config) >= 0;
    flags.put(target, supported);
}

fn video_format_of(codec: Codec) -> i32 {
    match codec {
        Codec::H264 => 0,
        Codec::Hevc => 1,
        Codec::Av1 => 2,
    }
}

pub fn validate_encoder<B: ProbeBackend>(
    backend: &mut B,
    encoder: EncoderKind,
    active_hevc_mode: i32,
    active_av1_mode: i32,
    force_video_header_replace: bool,
    expect_failure: bool,
) -> Option<ProbedCodecs> {
    let encoder_name = encoder.name();
    info!("Trying encoder [{encoder_name}]");
    let mut failure = FailureLog {
        armed: true,
        encoder: encoder_name,
    };

    let test_hevc = active_hevc_mode >= 2 || (active_hevc_mode == 0 && !encoder.h264_only());
    let test_av1 = active_av1_mode >= 2 || (active_av1_mode == 0 && !encoder.h264_only());

    let mut h264 = CodecFlags::default();
    let mut hevc = CodecFlags::default();
    let mut av1 = CodecFlags::default();
    h264.set_all();
    hevc.set_all();
    av1.set_all();

    let mut max_ref_config = probe_config(1, 1, 0, 0, 0);
    let mut autoselect_config = probe_config(0, 1, 0, 0, 0);

    if !backend.reset_display(&autoselect_config) {
        return None;
    }
    if !backend.is_codec_supported(encoder.codec_name(Codec::H264), &autoselect_config) {
        failure.disable();
        info!("Encoder [{encoder_name}] is not supported on this GPU");
        return None;
    }

    let mut max_ref_h264 = if expect_failure {
        -1
    } else {
        backend.validate_config(&max_ref_config)
    };
    let autoselect_h264 = if max_ref_h264 >= 0 {
        max_ref_h264
    } else {
        backend.validate_config(&autoselect_config)
    };
    if autoselect_h264 < 0 {
        return None;
    } else if expect_failure {
        max_ref_h264 = backend.validate_config(&max_ref_config);
    }

    h264.put(
        CodecFlag::VuiParameters,
        has_vui(max_ref_h264) && has_vui(autoselect_h264),
    );
    h264.put(CodecFlag::RefFramesRestrict, max_ref_h264 >= 0);
    h264.put(CodecFlag::Passed, true);

    probe_codec(
        backend,
        &mut hevc,
        &CodecProbe {
            name: encoder.codec_name(Codec::Hevc),
            video_format: 1,
            tested: test_hevc,
        },
        max_ref_h264,
        &mut max_ref_config,
        &mut autoselect_config,
    );
    probe_codec(
        backend,
        &mut av1,
        &CodecProbe {
            name: encoder.codec_name(Codec::Av1),
            video_format: 2,
            tested: test_av1,
        },
        max_ref_h264,
        &mut max_ref_config,
        &mut autoselect_config,
    );

    probe_extra(backend, &mut h264, encoder, Codec::H264, ExtraProbe::Yuv444);
    h264.put(CodecFlag::DynamicRange, false);
    h264.put(CodecFlag::DynamicRangeYuv444, false);

    for kind in [
        ExtraProbe::Yuv444,
        ExtraProbe::Yuv420Hdr,
        ExtraProbe::Yuv444Hdr,
    ] {
        probe_extra(backend, &mut hevc, encoder, Codec::Hevc, kind);
    }
    for kind in [
        ExtraProbe::Yuv444,
        ExtraProbe::Yuv420Hdr,
        ExtraProbe::Yuv444Hdr,
    ] {
        probe_extra(backend, &mut av1, encoder, Codec::Av1, kind);
    }

    h264.put(
        CodecFlag::VuiParameters,
        h264.get(CodecFlag::VuiParameters) && !force_video_header_replace,
    );
    hevc.put(
        CodecFlag::VuiParameters,
        hevc.get(CodecFlag::VuiParameters) && !force_video_header_replace,
    );

    if !h264.get(CodecFlag::VuiParameters) {
        warn!("{encoder_name}: h264 missing sps->vui parameters");
    }
    if hevc.get(CodecFlag::Passed) && !hevc.get(CodecFlag::VuiParameters) {
        warn!("{encoder_name}: hevc missing sps->vui parameters");
    }

    failure.disable();
    Some(ProbedCodecs { h264, hevc, av1 })
}

pub fn adjust_encoder_constraints(
    encoder: EncoderKind,
    active_mode: &mut i32,
    flags: CodecFlags,
    label: &str,
) {
    let dynamic_range = flags.get(CodecFlag::DynamicRange);
    let dynamic_range_444 = flags.get(CodecFlag::DynamicRangeYuv444);
    let unsupported = if *active_mode == 5 && !dynamic_range && !dynamic_range_444 {
        Some(format!("{label} Main10 Rext10_444"))
    } else if *active_mode == 4 && !dynamic_range_444 {
        Some(format!("{label} Rext10_444"))
    } else if *active_mode == 3 && !dynamic_range {
        Some(format!("{label} Main10"))
    } else if *active_mode == 2 && !flags.get(CodecFlag::Passed) {
        Some(label.to_owned())
    } else {
        None
    };
    if let Some(description) = unsupported {
        warn!(
            "Encoder [{}] does not support {description} on this system",
            encoder.name()
        );
        *active_mode = 0;
    }
}

fn derive_active_mode(active_mode: &mut i32, flags: CodecFlags, label: &str) {
    if *active_mode != 0 {
        return;
    }
    *active_mode = 1;
    if flags.get(CodecFlag::Passed) {
        *active_mode = 2;
        if flags.get(CodecFlag::DynamicRange) {
            *active_mode += 1;
        }
        if flags.get(CodecFlag::DynamicRangeYuv444) {
            *active_mode += 2;
        }
    }
    debug!("ENCODER STATUS ACTIVE_{label}_MODE: {active_mode}");
}

fn log_codec(label: &str, flags: CodecFlags) {
    debug!("------  {label} ------");
    for flag in CodecFlag::ALL {
        debug!(
            "{}{}",
            flag.name(),
            if flags.get(flag) {
                ": supported"
            } else {
                ": unsupported"
            }
        );
    }
    debug!("-------------------");
}

pub fn meets_codec_requirements(probed: &ProbedCodecs, hevc_mode: i32, av1_mode: i32) -> bool {
    let (hevc, av1) = (probed.hevc, probed.av1);
    if (hevc_mode >= 2 && !hevc.get(CodecFlag::Passed))
        || (av1_mode >= 2 && !av1.get(CodecFlag::Passed))
    {
        return false;
    }
    let lacks_any_ten_bit = |flags: CodecFlags| {
        !flags.get(CodecFlag::DynamicRange) && !flags.get(CodecFlag::DynamicRangeYuv444)
    };
    if (hevc_mode == 5 && lacks_any_ten_bit(hevc)) || (av1_mode == 5 && lacks_any_ten_bit(av1)) {
        return false;
    }
    if (hevc_mode == 4 && !hevc.get(CodecFlag::DynamicRangeYuv444))
        || (av1_mode == 4 && !av1.get(CodecFlag::DynamicRangeYuv444))
    {
        return false;
    }
    !((hevc_mode == 3 && !hevc.get(CodecFlag::DynamicRange))
        || (av1_mode == 3 && !av1.get(CodecFlag::DynamicRange)))
}

pub fn finalize_probe(
    encoder: EncoderKind,
    probed: ProbedCodecs,
    hevc_mode: i32,
    av1_mode: i32,
) -> EncoderCapabilities {
    let encoder_name = encoder.name();
    let mut active_hevc_mode = hevc_mode;
    let mut active_av1_mode = av1_mode;
    adjust_encoder_constraints(encoder, &mut active_hevc_mode, probed.hevc, "HEVC");
    adjust_encoder_constraints(encoder, &mut active_av1_mode, probed.av1, "AV1");

    log_codec("h264", probed.h264);
    info!(
        "Found H.264 encoder: {} [{encoder_name}]",
        encoder.codec_name(Codec::H264)
    );

    if probed.hevc.get(CodecFlag::Passed) {
        log_codec("hevc", probed.hevc);
        info!(
            "Found HEVC encoder: {} [{encoder_name}]",
            encoder.codec_name(Codec::Hevc)
        );
    }
    if probed.av1.get(CodecFlag::Passed) {
        log_codec("av1", probed.av1);
        info!(
            "Found AV1 encoder: {} [{encoder_name}]",
            encoder.codec_name(Codec::Av1)
        );
    }

    derive_active_mode(&mut active_hevc_mode, probed.hevc, "HEVC");
    derive_active_mode(&mut active_av1_mode, probed.av1, "AV1");

    EncoderCapabilities::from_probe(
        encoder,
        probed.h264,
        probed.hevc,
        probed.av1,
        active_hevc_mode,
        active_av1_mode,
    )
}

pub fn log_no_encoder(adapter_name: &str, output_name: &str) {
    error!("Unable to find display or encoder during startup.");
    if !adapter_name.is_empty() || !output_name.is_empty() {
        error!("Please ensure your manually chosen GPU and monitor are connected and powered on.");
    } else {
        error!("Please check that a display is connected and powered on.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type SupportedFn = Box<dyn Fn(&ClientConfig) -> bool>;
    type ValidateFn = Box<dyn Fn(&ClientConfig) -> i32>;

    struct Mock {
        display_ok: bool,
        supported: SupportedFn,
        validate: ValidateFn,
        calls: Vec<String>,
    }

    impl Mock {
        fn all_pass() -> Self {
            Self {
                display_ok: true,
                supported: Box::new(|_| true),
                validate: Box::new(|_| VUI_PARAMS),
                calls: Vec::new(),
            }
        }
    }

    impl ProbeBackend for Mock {
        fn reset_display(&mut self, config: &ClientConfig) -> bool {
            self.calls.push(format!(
                "display f{} dr{} c{} r{}",
                config.video_format,
                config.dynamic_range,
                config.chroma_sampling_type,
                config.num_ref_frames
            ));
            self.display_ok
        }

        fn is_codec_supported(&mut self, codec_name: &str, config: &ClientConfig) -> bool {
            self.calls.push(format!("supported {codec_name}"));
            (self.supported)(config)
        }

        fn validate_config(&mut self, config: &ClientConfig) -> i32 {
            self.calls.push(format!(
                "validate f{} dr{} c{} r{}",
                config.video_format,
                config.dynamic_range,
                config.chroma_sampling_type,
                config.num_ref_frames
            ));
            (self.validate)(config)
        }
    }

    fn validate_calls(mock: &Mock) -> Vec<&str> {
        mock.calls
            .iter()
            .filter(|call| call.starts_with("validate"))
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn everything_passing_gives_mode_five_for_hevc_and_av1() {
        let mut mock = Mock::all_pass();
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false)
            .expect("encoder validates");
        for flags in [probed.h264, probed.hevc, probed.av1] {
            assert!(flags.get(CodecFlag::Passed));
            assert!(flags.get(CodecFlag::Yuv444));
            assert!(flags.get(CodecFlag::VuiParameters));
            assert!(flags.get(CodecFlag::RefFramesRestrict));
        }
        assert!(!probed.h264.get(CodecFlag::DynamicRange));
        assert!(!probed.h264.get(CodecFlag::DynamicRangeYuv444));
        assert!(probed.hevc.get(CodecFlag::DynamicRange));
        assert!(probed.av1.get(CodecFlag::DynamicRangeYuv444));
        let capabilities = finalize_probe(EncoderKind::Nvenc, probed, 0, 0);
        assert_eq!(capabilities.active_hevc_mode, 5);
        assert_eq!(capabilities.active_av1_mode, 5);
    }

    #[test]
    fn validation_order_matches_validate_encoder() {
        let mut mock = Mock::all_pass();
        validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false)
            .expect("encoder validates");
        assert_eq!(
            validate_calls(&mock),
            vec![
                "validate f0 dr0 c0 r1",
                "validate f1 dr0 c0 r1",
                "validate f2 dr0 c0 r1",
                "validate f0 dr0 c1 r0",
                "validate f1 dr0 c1 r0",
                "validate f1 dr1 c0 r0",
                "validate f1 dr1 c1 r0",
                "validate f2 dr0 c1 r0",
                "validate f2 dr1 c0 r0",
                "validate f2 dr1 c1 r0",
            ]
        );
    }

    #[test]
    fn failing_max_ref_h264_falls_back_to_autoselect_and_skips_hevc_autoselect() {
        let mut mock = Mock::all_pass();
        mock.validate = Box::new(|config| {
            if config.video_format == 0 && config.num_ref_frames == 1 {
                -1
            } else {
                VUI_PARAMS
            }
        });
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false)
            .expect("encoder validates");
        assert!(!probed.h264.get(CodecFlag::RefFramesRestrict));
        assert!(probed.hevc.get(CodecFlag::RefFramesRestrict));
        assert_eq!(
            &validate_calls(&mock)[..3],
            [
                "validate f0 dr0 c0 r1",
                "validate f0 dr0 c0 r0",
                "validate f1 dr0 c0 r1"
            ]
        );
    }

    #[test]
    fn hevc_failing_max_ref_after_h264_success_is_not_passed() {
        let mut mock = Mock::all_pass();
        mock.validate = Box::new(|config| {
            if config.video_format == 1 && config.num_ref_frames == 1 {
                -1
            } else {
                VUI_PARAMS
            }
        });
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false)
            .expect("encoder validates");
        assert!(!probed.hevc.get(CodecFlag::Passed));
        assert!(!probed.hevc.get(CodecFlag::RefFramesRestrict));
        assert!(probed.hevc.get(CodecFlag::VuiParameters));
    }

    #[test]
    fn h264_failing_both_probes_fails_the_encoder() {
        let mut mock = Mock::all_pass();
        mock.validate = Box::new(|_| -1);
        assert!(validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false).is_none());
        assert_eq!(validate_calls(&mock).len(), 2);
    }

    #[test]
    fn unsupported_h264_fails_before_any_validation() {
        let mut mock = Mock::all_pass();
        mock.supported = Box::new(|_| false);
        assert!(validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false).is_none());
        assert!(validate_calls(&mock).is_empty());
    }

    #[test]
    fn missing_display_fails_the_encoder() {
        let mut mock = Mock::all_pass();
        mock.display_ok = false;
        assert!(validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false).is_none());
    }

    #[test]
    fn unsupported_hevc_and_av1_clear_their_flags() {
        let mut mock = Mock::all_pass();
        mock.supported = Box::new(|config| config.video_format == 0);
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false)
            .expect("encoder validates");
        assert_eq!(probed.hevc, CodecFlags::default());
        assert_eq!(probed.av1, CodecFlags::default());
        let capabilities = finalize_probe(EncoderKind::Nvenc, probed, 0, 0);
        assert_eq!(capabilities.active_hevc_mode, 1);
        assert_eq!(capabilities.active_av1_mode, 1);
    }

    #[test]
    fn mode_one_skips_the_codec_entirely() {
        let mut mock = Mock::all_pass();
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 1, 1, false, false)
            .expect("encoder validates");
        assert_eq!(probed.hevc, CodecFlags::default());
        assert_eq!(probed.av1, CodecFlags::default());
        assert!(
            validate_calls(&mock)
                .iter()
                .all(|call| call.starts_with("validate f0"))
        );
        let capabilities = finalize_probe(EncoderKind::Nvenc, probed, 1, 1);
        assert_eq!(capabilities.active_hevc_mode, 1);
        assert_eq!(capabilities.active_av1_mode, 1);
    }

    #[test]
    fn explicit_mode_two_tests_only_that_codec() {
        let mut mock = Mock::all_pass();
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 2, 1, false, false)
            .expect("encoder validates");
        assert!(probed.hevc.get(CodecFlag::Passed));
        assert_eq!(probed.av1, CodecFlags::default());
        assert_eq!(
            finalize_probe(EncoderKind::Nvenc, probed, 2, 1).active_hevc_mode,
            2
        );
    }

    #[test]
    fn requested_ten_bit_mode_without_support_falls_back_to_auto() {
        let mut mock = Mock::all_pass();
        mock.validate = Box::new(|config| {
            if config.dynamic_range == 1 {
                -1
            } else {
                VUI_PARAMS
            }
        });
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 3, 0, false, false)
            .expect("encoder validates");
        let capabilities = finalize_probe(EncoderKind::Nvenc, probed, 3, 0);
        assert_eq!(capabilities.active_hevc_mode, 2);
        assert_eq!(capabilities.active_av1_mode, 2);
    }

    #[test]
    fn requested_modes_that_are_met_stay_as_requested() {
        let mut mock = Mock::all_pass();
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 3, 4, false, false)
            .expect("encoder validates");
        let capabilities = finalize_probe(EncoderKind::Nvenc, probed, 3, 4);
        assert_eq!(capabilities.active_hevc_mode, 3);
        assert_eq!(capabilities.active_av1_mode, 4);
    }

    #[test]
    fn hdr_support_only_without_yuv444_gives_mode_three() {
        let mut mock = Mock::all_pass();
        mock.validate = Box::new(|config| {
            if config.dynamic_range == 1 && config.chroma_sampling_type == 1 {
                -1
            } else {
                VUI_PARAMS
            }
        });
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false)
            .expect("encoder validates");
        let capabilities = finalize_probe(EncoderKind::Nvenc, probed, 0, 0);
        assert_eq!(capabilities.active_hevc_mode, 3);
        assert_eq!(capabilities.active_av1_mode, 3);
        assert!(capabilities.yuv444[1]);
        assert!(!capabilities.dynamic_range_yuv444[1]);
    }

    #[test]
    fn sps_without_vui_is_recorded_per_codec() {
        let mut mock = Mock::all_pass();
        mock.validate = Box::new(|config| {
            if config.video_format == 1 {
                0
            } else {
                VUI_PARAMS
            }
        });
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false)
            .expect("encoder validates");
        assert!(probed.h264.get(CodecFlag::VuiParameters));
        assert!(!probed.hevc.get(CodecFlag::VuiParameters));
        assert!(probed.av1.get(CodecFlag::VuiParameters));
    }

    #[test]
    fn forced_header_replace_clears_the_vui_flags_of_h264_and_hevc_only() {
        let mut mock = Mock::all_pass();
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, true, false)
            .expect("encoder validates");
        assert!(!probed.h264.get(CodecFlag::VuiParameters));
        assert!(!probed.hevc.get(CodecFlag::VuiParameters));
        assert!(probed.av1.get(CodecFlag::VuiParameters));
    }

    #[test]
    fn failed_extra_probe_keeps_the_stale_set_bits_of_an_unpassed_codec() {
        let mut mock = Mock::all_pass();
        mock.validate = Box::new(|config| {
            if config.video_format == 2 {
                -1
            } else {
                VUI_PARAMS
            }
        });
        let probed = validate_encoder(&mut mock, EncoderKind::Nvenc, 0, 0, false, false)
            .expect("encoder validates");
        assert!(!probed.av1.get(CodecFlag::Passed));
        assert!(probed.av1.get(CodecFlag::DynamicRange));
        let capabilities = EncoderCapabilities::from_probe(
            EncoderKind::Nvenc,
            probed.h264,
            probed.hevc,
            probed.av1,
            1,
            1,
        );
        assert!(!capabilities.dynamic_range[2]);
    }
}
