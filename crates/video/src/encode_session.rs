use std::sync::Arc;

use meta_deck_amf::{AmfEncoder, AmfStreamEncoder, EncodeRequest, HdrInput};
use meta_deck_capture::{
    Converter, ConverterConfig, Frame, GpuDevice, HdrMetadata, OutputFormat, SunshineColorspace,
};
use meta_deck_nvenc::{Colorspace, EncodedFrame, Encoder, PixelFormat, StreamEncoder, VideoConfig};
use tracing::error;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

use crate::adapter::create_encode_device;
use crate::display::DisplayShared;
use crate::encoder_kind::EncoderKind;
use crate::error::{Result, VideoError};
use crate::flags::{CodecFlag, CodecFlags};
use crate::hardware_probe::is_codec_supported;
use crate::settings::{ClientConfig, VideoSettings};

pub struct EncodeDevice {
    gpu: GpuDevice,
    display: Arc<DisplayShared>,
    colorspace: Colorspace,
    capture_colorspace: SunshineColorspace,
    pixel_format: PixelFormat,
    encoder: EncoderKind,
}

pub fn output_format_for(pixel_format: PixelFormat) -> OutputFormat {
    match pixel_format {
        PixelFormat::Nv12 => OutputFormat::Nv12,
        PixelFormat::P010 => OutputFormat::P010,
        PixelFormat::Ayuv => OutputFormat::Ayuv,
        PixelFormat::Yuv444p16 => OutputFormat::Yuv444Planar16,
    }
}

impl EncodeDevice {
    pub fn new(
        display: &Arc<DisplayShared>,
        config: &ClientConfig,
        encoder: EncoderKind,
    ) -> Result<Self> {
        let video = config.to_video_config()?;
        let colorspace = Colorspace::from_client_config(&video, display.is_hdr);
        let capture_colorspace = SunshineColorspace::from_client_config(
            config.encoder_csc_mode,
            config.dynamic_range,
            display.is_hdr,
        );

        if config.is_yuv444() && !encoder.yuv444_support() {
            return Err(VideoError::InvalidConfig(
                "the encoder does not support YUV 4:4:4".to_owned(),
            ));
        }
        let pixel_format = PixelFormat::from_stream(colorspace.bit_depth, video.chroma_sampling);

        let gpu = create_encode_device(&display.adapter)?;
        Ok(Self {
            gpu,
            display: Arc::clone(display),
            colorspace,
            capture_colorspace,
            pixel_format,
            encoder,
        })
    }

    pub fn colorspace(&self) -> Colorspace {
        self.colorspace
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionCaps {
    pub passed: bool,
    pub ref_frames_restrict: bool,
    pub yuv444: bool,
    pub dynamic_range: bool,
    pub dynamic_range_yuv444: bool,
}

impl SessionCaps {
    pub fn probing() -> Self {
        Self {
            passed: true,
            ref_frames_restrict: true,
            yuv444: true,
            dynamic_range: true,
            dynamic_range_yuv444: true,
        }
    }

    pub fn from_flags(flags: CodecFlags) -> Self {
        Self {
            passed: flags.get(CodecFlag::Passed),
            ref_frames_restrict: flags.get(CodecFlag::RefFramesRestrict),
            yuv444: flags.get(CodecFlag::Yuv444),
            dynamic_range: flags.get(CodecFlag::DynamicRange),
            dynamic_range_yuv444: flags.get(CodecFlag::DynamicRangeYuv444),
        }
    }
}

fn hdr_input(metadata: &HdrMetadata) -> HdrInput {
    HdrInput {
        display_primaries: metadata.display_primaries.map(|point| [point.x, point.y]),
        white_point: [metadata.white_point.x, metadata.white_point.y],
        max_display_luminance: metadata.max_display_luminance,
        min_display_luminance: metadata.min_display_luminance,
        max_content_light_level: metadata.max_content_light_level,
        max_frame_average_light_level: metadata.max_frame_average_light_level,
    }
}

enum SessionEncoder {
    Nvenc(StreamEncoder),
    Amf(AmfStreamEncoder),
}

impl SessionEncoder {
    fn input_texture(&self) -> &ID3D11Texture2D {
        match self {
            Self::Nvenc(encoder) => encoder.encoder().input_texture(),
            Self::Amf(encoder) => encoder.encoder().input_texture(),
        }
    }
}

fn check_avcodec_session(
    encoder: EncoderKind,
    display: &DisplayShared,
    config: &ClientConfig,
    video: &VideoConfig,
    caps: SessionCaps,
) -> Result<()> {
    let name = encoder.codec_name(video.codec);
    if !caps.passed || !is_codec_supported(display.adapter.vendor_id, name, config) {
        error!("{}: {name} mode not supported", encoder.name());
        return Err(VideoError::InvalidConfig(format!(
            "{name} mode not supported"
        )));
    }
    if config.is_yuv444() {
        if !caps.yuv444 {
            error!("{name}: YUV 4:4:4 not supported");
            return Err(VideoError::InvalidConfig(format!(
                "{name}: YUV 4:4:4 not supported"
            )));
        }
        if config.is_hdr_requested() && !caps.dynamic_range_yuv444 {
            error!("{name}: YUV 4:4:4 dynamic range not supported");
            return Err(VideoError::InvalidConfig(format!(
                "{name}: YUV 4:4:4 dynamic range not supported"
            )));
        }
    } else if config.is_hdr_requested() && !caps.dynamic_range {
        error!("{name}: dynamic range not supported");
        return Err(VideoError::InvalidConfig(format!(
            "{name}: dynamic range not supported"
        )));
    }
    Ok(())
}

pub struct EncodeSession {
    encoder: Option<SessionEncoder>,
    kind: EncoderKind,
    converter: Converter,
    _gpu: GpuDevice,
    _display: Arc<DisplayShared>,
}

impl EncodeSession {
    pub fn create(
        device: EncodeDevice,
        config: &ClientConfig,
        settings: &VideoSettings,
        caps: SessionCaps,
    ) -> Result<Self> {
        let video: VideoConfig = config.to_video_config()?;
        let encoder = match device.encoder {
            EncoderKind::Nvenc => SessionEncoder::Nvenc(StreamEncoder::new(Encoder::new(
                device.gpu.device(),
                &video,
                device.colorspace,
                &settings.nvenc,
            )?)),
            EncoderKind::Amdvce => {
                check_avcodec_session(device.encoder, &device.display, config, &video, caps)?;
                let hdr = if device.colorspace.is_hdr() {
                    let metadata = device.display.hdr_metadata.as_ref().map(hdr_input);
                    if metadata.is_none() {
                        error!(
                            "Couldn't get display hdr metadata when colorspace selection indicates it should have one"
                        );
                    }
                    metadata
                } else {
                    None
                };
                let request = EncodeRequest {
                    video: &video,
                    colorspace: device.colorspace,
                    options: &settings.amd,
                    ref_frames_restrict: caps.ref_frames_restrict,
                    max_bitrate_kbps: settings.max_bitrate,
                    hdr,
                };
                SessionEncoder::Amf(AmfStreamEncoder::new(AmfEncoder::new(
                    device.gpu.device(),
                    &request,
                )?))
            }
        };

        let converter_config = ConverterConfig::for_display(
            &device.display.info,
            video.width,
            video.height,
            output_format_for(device.pixel_format),
            device.capture_colorspace,
            settings.fp16_sdr_gamma_encoded,
        );
        let converter = Converter::new(&device.gpu, encoder.input_texture(), converter_config)?;

        Ok(Self {
            encoder: Some(encoder),
            kind: device.encoder,
            converter,
            _gpu: device.gpu,
            _display: device.display,
        })
    }

    fn encoder_mut(&mut self) -> &mut SessionEncoder {
        self.encoder
            .as_mut()
            .expect("the encoder is only taken when the session is consumed")
    }

    pub fn kind(&self) -> EncoderKind {
        self.kind
    }

    pub fn convert(&mut self, frame: &Frame) -> Result<()> {
        Ok(self.converter.convert(frame)?)
    }

    pub fn request_idr_frame(&mut self) {
        match self.encoder_mut() {
            SessionEncoder::Nvenc(encoder) => encoder.request_idr_frame(),
            SessionEncoder::Amf(encoder) => encoder.request_idr_frame(),
        }
    }

    pub fn request_normal_frame(&mut self) {
        match self.encoder_mut() {
            SessionEncoder::Nvenc(encoder) => encoder.request_normal_frame(),
            SessionEncoder::Amf(encoder) => encoder.request_normal_frame(),
        }
    }

    pub fn invalidate_ref_frames(&mut self, first_frame: i64, last_frame: i64) {
        match self.encoder_mut() {
            SessionEncoder::Nvenc(encoder) => {
                encoder.invalidate_ref_frames(first_frame as u64, last_frame as u64)
            }
            SessionEncoder::Amf(encoder) => {
                encoder.invalidate_ref_frames(first_frame as u64, last_frame as u64)
            }
        }
    }

    pub fn encode_frame(&mut self, frame_index: i64) -> Result<Vec<EncodedFrame>> {
        match self.encoder_mut() {
            SessionEncoder::Nvenc(encoder) => Ok(vec![encoder.encode_frame(frame_index as u64)?]),
            SessionEncoder::Amf(encoder) => Ok(encoder.encode_frame(frame_index as u64)?),
        }
    }

    pub fn into_async_teardown(mut self) {
        match self.encoder.take() {
            Some(SessionEncoder::Nvenc(encoder)) if self.kind.async_teardown() => {
                encoder.teardown_async();
            }
            Some(encoder) => drop(encoder),
            None => {}
        }
    }
}

pub fn log_session_failure(error: &VideoError) {
    error!("Could not create the encode session: {error}");
}
