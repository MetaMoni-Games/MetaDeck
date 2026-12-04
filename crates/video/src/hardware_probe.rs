use std::sync::Arc;

use meta_deck_amf::{VersionParts, VersionQuery, make_full_version, query_runtime_version};
use meta_deck_capture::{
    Duplicator, adapter_vendor_ids, mark_encoders_enumerated, needs_encoder_reenumeration,
};
use meta_deck_nvenc::Codec;
use tracing::{error, info, warn};

use crate::capabilities::EncoderCapabilities;
use crate::display::{DisplayShared, capture_config, reset_display};
use crate::encode_session::{EncodeDevice, EncodeSession, SessionCaps, log_session_failure};
use crate::encoder_kind::EncoderKind;
use crate::error::{Result, VideoError};
use crate::probe::{
    ProbeBackend, ProbedCodecs, VUI_PARAMS, finalize_probe, log_no_encoder,
    meets_codec_requirements, validate_encoder,
};
use crate::settings::{ClientConfig, VideoSettings};
use crate::sps::validate_sps;

const VENDOR_AMD: u32 = 0x1002;
const VENDOR_INTEL: u32 = 0x8086;
const VENDOR_NVIDIA: u32 = 0x10de;
const VENDOR_QUALCOMM: u32 = 0x4D4F_4351;
const VENDOR_QUALCOMM_ALTERNATE: u32 = 0x5143;
const AMF_AV1_MINIMUM: (i64, i64, i64, i64) = (1, 4, 30, 0);
const AMF_HDR_MINIMUM: (i64, i64, i64, i64) = (1, 4, 23, 0);

pub fn is_codec_supported_on_vendor(vendor_id: u32, codec_name: &str) -> bool {
    match vendor_id {
        VENDOR_AMD => codec_name.ends_with("_amf"),
        VENDOR_INTEL => codec_name.ends_with("_qsv"),
        VENDOR_NVIDIA => codec_name.ends_with("_nvenc"),
        VENDOR_QUALCOMM | VENDOR_QUALCOMM_ALTERNATE => codec_name.ends_with("_mf"),
        _ => {
            warn!("Unknown GPU vendor ID: {vendor_id:08X}");
            true
        }
    }
}

fn encoder_vendor(encoder: EncoderKind) -> u32 {
    match encoder {
        EncoderKind::Nvenc => VENDOR_NVIDIA,
        EncoderKind::Amdvce => VENDOR_AMD,
    }
}

pub fn encoders_for_vendors(vendors: &[u32]) -> Vec<EncoderKind> {
    EncoderKind::PROBE_ORDER
        .into_iter()
        .filter(|encoder| {
            let present = vendors.is_empty() || vendors.contains(&encoder_vendor(*encoder));
            if !present {
                info!(
                    "Encoder [{}] skipped: this PC has no GPU of its vendor",
                    encoder.name()
                );
            }
            present
        })
        .collect()
}

fn full_version(parts: (i64, i64, i64, i64)) -> u64 {
    make_full_version(parts.0, parts.1, parts.2, parts.3)
}

pub fn amf_version_allows(query: VersionQuery, video_format: i32, dynamic_range: i32) -> bool {
    match query {
        VersionQuery::Version(version) => {
            let parts = VersionParts::from_full(version);
            if video_format == 2 && version < full_version(AMF_AV1_MINIMUM) {
                warn!("AV1 encoding is disabled on AMF version {parts}");
                warn!("If your AMD GPU supports AV1 encoding, update your graphics drivers!");
                return false;
            }
            if dynamic_range != 0 && version < full_version(AMF_HDR_MINIMUM) {
                warn!("HDR encoding is disabled on AMF version {parts}");
                warn!(
                    "If your AMD GPU supports HEVC Main10 encoding, update your graphics drivers!"
                );
                return false;
            }
            true
        }
        VersionQuery::QueryFailed(status) => {
            warn!("AMFQueryVersion() failed: {status}");
            true
        }
        VersionQuery::MissingExport => {
            warn!("AMF DLL missing export: AMFQueryVersion");
            true
        }
        VersionQuery::LoadFailed => {
            warn!("Detected AMD GPU but AMF failed to load");
            true
        }
    }
}

pub fn is_codec_supported(vendor_id: u32, codec_name: &str, config: &ClientConfig) -> bool {
    if !is_codec_supported_on_vendor(vendor_id, codec_name) {
        return false;
    }
    if vendor_id == VENDOR_AMD {
        return amf_version_allows(
            query_runtime_version(),
            config.video_format,
            config.dynamic_range,
        );
    }
    true
}

struct HardwareBackend<'a> {
    settings: &'a VideoSettings,
    encoder: EncoderKind,
    duplicator: Option<Duplicator>,
    display: Option<Arc<DisplayShared>>,
}

impl HardwareBackend<'_> {
    fn try_validate(&mut self, config: &ClientConfig) -> Result<i32> {
        let display = self
            .display
            .clone()
            .ok_or_else(|| VideoError::InvalidConfig("no display".to_owned()))?;

        let device = EncodeDevice::new(&display, config, self.encoder)?;
        let mut session =
            EncodeSession::create(device, config, self.settings, SessionCaps::probing())?;

        let dummy = display
            .dummy
            .as_ref()
            .ok_or_else(|| VideoError::InvalidConfig("no dummy image".to_owned()))?;
        session.convert(dummy)?;

        session.request_idr_frame();

        let packet = loop {
            let mut packets = session.encode_frame(1)?;
            if !packets.is_empty() {
                break packets.swap_remove(0);
            }
        };
        if !packet.idr {
            error!("First packet type is not an IDR frame");
            return Err(VideoError::InvalidConfig(
                "first packet is not an IDR frame".to_owned(),
            ));
        }

        let mut flag = 0;
        if config.video_format <= 1 {
            let has_vui = if self.encoder.checks_sps_vui() {
                let codec = if config.video_format == 1 {
                    Codec::Hevc
                } else {
                    Codec::H264
                };
                validate_sps(&packet.data, codec)
            } else {
                true
            };
            if has_vui {
                flag |= VUI_PARAMS;
            }
        }
        Ok(flag)
    }
}

impl ProbeBackend for HardwareBackend<'_> {
    fn reset_display(&mut self, config: &ClientConfig) -> bool {
        let wanted = capture_config(self.settings, config, &self.settings.output_name);
        let reusable = self.display.is_some()
            && self.duplicator.as_ref().is_some_and(|duplicator| {
                *duplicator.config() == wanted && duplicator.is_current()
            });
        if reusable {
            return true;
        }
        self.display = None;
        reset_display(
            &mut self.duplicator,
            self.settings,
            config,
            &self.settings.output_name,
        );
        self.display = self
            .duplicator
            .as_ref()
            .map(|duplicator| Arc::new(DisplayShared::from_duplicator(duplicator)));
        self.duplicator.is_some()
    }

    fn is_codec_supported(&mut self, codec_name: &str, config: &ClientConfig) -> bool {
        match self.display.as_ref() {
            Some(display) => is_codec_supported(display.adapter.vendor_id, codec_name, config),
            None => false,
        }
    }

    fn validate_config(&mut self, config: &ClientConfig) -> i32 {
        match self.try_validate(config) {
            Ok(flag) => flag,
            Err(source) => {
                log_session_failure(&source);
                -1
            }
        }
    }
}

fn validate(
    settings: &VideoSettings,
    encoder: EncoderKind,
    hevc_mode: i32,
    av1_mode: i32,
    expect_failure: bool,
) -> Option<ProbedCodecs> {
    let mut backend = HardwareBackend {
        settings,
        encoder,
        duplicator: None,
        display: None,
    };
    validate_encoder(
        &mut backend,
        encoder,
        hevc_mode,
        av1_mode,
        settings.force_video_header_replace,
        expect_failure,
    )
}

pub fn probe_encoders(
    settings: &VideoSettings,
    previous: Option<EncoderKind>,
) -> Result<EncoderCapabilities> {
    let hevc_mode = settings.hevc_mode;
    let av1_mode = settings.av1_mode;
    let expects_failure = |encoder: EncoderKind| previous.is_some_and(|kind| kind != encoder);

    info!(
        "// Testing for available encoders, this may generate errors. You can safely ignore those errors. //"
    );

    let mut encoder_list: Vec<EncoderKind> = encoders_for_vendors(&adapter_vendor_ids());
    let mut chosen: Option<(EncoderKind, ProbedCodecs)> = None;

    if hevc_mode >= 2 || av1_mode >= 2 {
        let mut position = 0;
        while position < encoder_list.len() {
            let encoder = encoder_list[position];
            let Some(probed) = validate(
                settings,
                encoder,
                hevc_mode,
                av1_mode,
                expects_failure(encoder),
            ) else {
                encoder_list.remove(position);
                continue;
            };
            if !meets_codec_requirements(&probed, hevc_mode, av1_mode) {
                position += 1;
                continue;
            }
            chosen = Some((encoder, probed));
            break;
        }
        if chosen.is_none() {
            error!("Couldn't find any working encoder that meets HEVC/AV1 requirements");
        }
    }

    if chosen.is_none() {
        let position = 0;
        while position < encoder_list.len() {
            let encoder = encoder_list[position];
            match validate(
                settings,
                encoder,
                hevc_mode,
                av1_mode,
                expects_failure(encoder),
            ) {
                Some(probed) => {
                    chosen = Some((encoder, probed));
                    break;
                }
                None => {
                    encoder_list.remove(position);
                }
            }
        }
    }

    let Some((encoder, probed)) = chosen else {
        log_no_encoder(&settings.adapter_name, &settings.output_name);
        return Err(VideoError::NoEncoder);
    };

    info!("");
    info!("// Ignore any errors mentioned above, they are not relevant. //");
    info!("");

    Ok(finalize_probe(encoder, probed, hevc_mode, av1_mode))
}

pub struct EncoderProber {
    settings: VideoSettings,
    chosen: Option<EncoderCapabilities>,
}

impl EncoderProber {
    pub fn new(settings: VideoSettings) -> Self {
        Self {
            settings,
            chosen: None,
        }
    }

    pub fn capabilities(&self) -> Option<&EncoderCapabilities> {
        self.chosen.as_ref()
    }

    pub fn forget(&mut self) {
        self.chosen = None;
    }

    pub fn probe(&mut self) -> Result<&EncoderCapabilities> {
        let always_reprobe = self
            .chosen
            .as_ref()
            .is_some_and(|chosen| chosen.encoder.always_reprobe());
        let needs_reprobe =
            self.chosen.is_none() || always_reprobe || needs_encoder_reenumeration();
        if needs_reprobe {
            let previous = self.chosen.take().map(|chosen| chosen.encoder);
            self.chosen = Some(probe_encoders(&self.settings, previous)?);
            mark_encoders_enumerated();
        }
        Ok(self
            .chosen
            .as_ref()
            .expect("the probe result was stored above"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meta_deck_amf::AmfStatus;

    #[test]
    fn nvenc_names_are_only_compatible_with_nvidia() {
        assert!(is_codec_supported_on_vendor(VENDOR_NVIDIA, "hevc_nvenc"));
        assert!(!is_codec_supported_on_vendor(VENDOR_AMD, "hevc_nvenc"));
        assert!(!is_codec_supported_on_vendor(VENDOR_INTEL, "h264_nvenc"));
        assert!(!is_codec_supported_on_vendor(VENDOR_QUALCOMM, "av1_nvenc"));
        assert!(!is_codec_supported_on_vendor(
            VENDOR_QUALCOMM_ALTERNATE,
            "av1_nvenc"
        ));
    }

    #[test]
    fn amf_names_are_only_compatible_with_amd() {
        assert!(is_codec_supported_on_vendor(VENDOR_AMD, "h264_amf"));
        assert!(!is_codec_supported_on_vendor(VENDOR_NVIDIA, "h264_amf"));
    }

    #[test]
    fn encoders_without_a_gpu_of_their_vendor_are_not_probed() {
        let microsoft_basic_render = 0x1414;
        assert_eq!(
            encoders_for_vendors(&[VENDOR_AMD, VENDOR_AMD, microsoft_basic_render]),
            vec![EncoderKind::Amdvce]
        );
        assert_eq!(
            encoders_for_vendors(&[VENDOR_NVIDIA, VENDOR_AMD, microsoft_basic_render]),
            EncoderKind::PROBE_ORDER.to_vec()
        );
        assert_eq!(
            encoders_for_vendors(&[VENDOR_NVIDIA, microsoft_basic_render]),
            vec![EncoderKind::Nvenc]
        );
        assert_eq!(encoders_for_vendors(&[]), EncoderKind::PROBE_ORDER.to_vec());
    }

    #[test]
    fn unknown_vendor_is_accepted_with_a_warning() {
        assert!(is_codec_supported_on_vendor(0x1234, "h264_nvenc"));
    }

    #[test]
    fn amf_version_gates_av1_and_hdr_like_display_vram() {
        let old_av1 = VersionQuery::Version(make_full_version(1, 4, 29, 0));
        assert!(!amf_version_allows(old_av1, 2, 0));
        assert!(amf_version_allows(old_av1, 1, 1));
        let old_hdr = VersionQuery::Version(make_full_version(1, 4, 22, 0));
        assert!(!amf_version_allows(old_hdr, 1, 1));
        assert!(amf_version_allows(old_hdr, 1, 0));
        let current = VersionQuery::Version(make_full_version(1, 4, 37, 0));
        assert!(amf_version_allows(current, 2, 1));
        assert!(amf_version_allows(VersionQuery::LoadFailed, 2, 1));
        assert!(amf_version_allows(
            VersionQuery::QueryFailed(AmfStatus(1)),
            2,
            1
        ));
        assert!(amf_version_allows(VersionQuery::MissingExport, 2, 1));
    }
}
