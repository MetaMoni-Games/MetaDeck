use std::ptr;
use std::slice;

use tracing::{debug, error, info};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::core::Interface;

use crate::api::Api;
use crate::bindings::{
    NV_ENC_BUFFER_USAGE, NV_ENC_INPUT_RESOURCE_TYPE, NV_ENC_LOCK_BITSTREAM,
    NV_ENC_LOCK_BITSTREAM_VER, NV_ENC_MAP_INPUT_RESOURCE, NV_ENC_PIC_FLAGS, NV_ENC_PIC_PARAMS,
    NV_ENC_PIC_PARAMS_VER, NV_ENC_PIC_STRUCT, NV_ENC_PIC_TYPE, NV_ENC_REGISTER_RESOURCE,
    NV_ENC_REGISTER_RESOURCE_VER,
};
use crate::caps::CodecCaps;
use crate::colorspace::nvenc_colorspace;
use crate::cuda::CudaInterop;
use crate::error::{NvencError, Result};
use crate::format::{dxgi_format_from_nvenc_format, nvenc_format};
use crate::options::NvencOptions;
use crate::params::{
    CodecContext, EncoderParams, build_encode_config, build_init_params, codec_guid,
    describe_created_encoder, validate_capabilities, validate_video_config,
};
use crate::rfi::{InvalidationPlan, ReferenceInvalidation};
use crate::session::{Session, create_async_event};
use crate::stats::FrameSizeLogger;
use crate::version::SdkVersion;
use meta_deck_codec::Colorspace;
use meta_deck_codec::EncodedFrame;
use meta_deck_codec::PixelFormat;
use meta_deck_codec::{Codec, VideoConfig};

const ASYNC_WAIT_TIMEOUT_MS: u32 = 100;
const PLANAR_YUV_PLANES: u32 = 3;

pub struct Encoder {
    session: Session,
    cuda: Option<CudaInterop>,
    input_texture: ID3D11Texture2D,
    input_format: DXGI_FORMAT,
    pixel_format: PixelFormat,
    params: EncoderParams,
    rfi: ReferenceInvalidation,
    frame_size_logger: FrameSizeLogger,
    _device: ID3D11Device,
}

unsafe impl Send for Encoder {}

struct LockedFrame {
    data: Vec<u8>,
    frame_index: u64,
    idr: bool,
}

fn codec_encoder_name(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "h264_nvenc",
        Codec::Hevc => "hevc_nvenc",
        Codec::Av1 => "av1_nvenc",
    }
}

fn create_input_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture: Option<ID3D11Texture2D> = None;
    if let Err(source) = unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) } {
        error!("NvEnc: couldn't create input texture");
        return Err(NvencError::Direct3D {
            call: "CreateTexture2D",
            source,
        });
    }
    texture.ok_or(NvencError::InvalidConfig(
        "CreateTexture2D returned no texture",
    ))
}

fn pic_flags_bits(flags: NV_ENC_PIC_FLAGS) -> u32 {
    u32::try_from(flags.0).expect("picture flags are non-negative")
}

impl Encoder {
    pub fn new(
        device: &ID3D11Device,
        video: &VideoConfig,
        colorspace: Colorspace,
        options: &NvencOptions,
    ) -> Result<Self> {
        validate_video_config(video)?;

        let pixel_format = PixelFormat::from_stream(colorspace.bit_depth, video.chroma_sampling);

        info!("Creating encoder [{}]", codec_encoder_name(video.codec));
        info!("Color coding: {}", colorspace.description());
        info!("Color depth: {}-bit", colorspace.bit_depth);
        info!(
            "Color range: {}",
            if colorspace.full_range {
                "JPEG"
            } else {
                "MPEG"
            }
        );

        let buffer_format = nvenc_format(pixel_format);
        let vui_colorspace = nvenc_colorspace(&colorspace);

        let api = Api::load()?;
        let mut cuda = if pixel_format == PixelFormat::Yuv444p16 {
            Some(CudaInterop::new(device)?)
        } else {
            None
        };
        let async_event = create_async_event()?;
        let opened = match &cuda {
            Some(interop) => api.open_session_cuda(interop.context()),
            None => api.open_session_ex(device),
        };
        let handle = opened.inspect_err(|error| {
            error!("NvEnc: {error}");
        })?;
        let mut session = Session::new(api, handle, Some(async_event));

        let encode_guid = codec_guid(video.codec);
        let encode_guids = session.api.encode_guids(handle).inspect_err(|error| {
            error!("NvEnc: {error}");
        })?;
        if !encode_guids.contains(&encode_guid) {
            error!("NvEnc: encoding format is not supported by the gpu");
            return Err(NvencError::CodecUnsupported(video.codec));
        }

        let caps = CodecCaps::query(|cap| session.api.encode_cap(handle, encode_guid, cap));
        let outcome = validate_capabilities(
            &caps,
            video.width,
            video.height,
            buffer_format,
            session.has_async_event(),
        )?;
        if !outcome.async_event {
            session.disable_async_event();
        }

        let mut params = EncoderParams {
            width: video.width,
            height: video.height,
            buffer_format,
            ref_frames_in_dpb: 0,
            rfi: outcome.rfi,
        };
        let context = CodecContext {
            video,
            options,
            caps: &caps,
            colorspace: vui_colorspace,
            buffer_format,
        };

        let mut init_params = build_init_params(&context, &params, outcome.async_event);
        let preset_config = session
            .api
            .preset_config_ex(
                handle,
                init_params.encodeGUID,
                init_params.presetGUID,
                init_params.tuningInfo,
            )
            .inspect_err(|error| {
                error!("NvEnc: {error}");
            })?;

        let mut encode_config = build_encode_config(preset_config.presetCfg, &context, &mut params);
        init_params.encodeConfig = &mut encode_config;

        session
            .api
            .initialize_encoder(handle, &mut init_params)
            .inspect_err(|error| {
                error!("NvEnc: {error}");
            })?;

        if let Some(event) = session.async_event_handle() {
            session
                .api
                .register_async_event(handle, event)
                .inspect_err(|error| {
                    error!("NvEnc: {error}");
                })?;
            session.async_registered = true;
        }

        session.output_bitstream =
            session
                .api
                .create_bitstream_buffer(handle)
                .inspect_err(|error| {
                    error!("NvEnc: {error}");
                })?;

        let input_format = dxgi_format_from_nvenc_format(buffer_format);
        let texture_height = if cuda.is_some() {
            params.height * PLANAR_YUV_PLANES
        } else {
            params.height
        };
        let input_texture =
            create_input_texture(device, params.width, texture_height, input_format)?;

        let mut register_resource = NV_ENC_REGISTER_RESOURCE {
            version: NV_ENC_REGISTER_RESOURCE_VER,
            resourceType: NV_ENC_INPUT_RESOURCE_TYPE::NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX,
            width: params.width,
            height: params.height,
            resourceToRegister: input_texture.as_raw(),
            bufferFormat: buffer_format,
            bufferUsage: NV_ENC_BUFFER_USAGE::NV_ENC_INPUT_IMAGE,
            ..Default::default()
        };
        if let Some(interop) = cuda.as_mut() {
            interop.register_input(&input_texture, params.width, params.height)?;
            register_resource.resourceType =
                NV_ENC_INPUT_RESOURCE_TYPE::NV_ENC_INPUT_RESOURCE_TYPE_CUDADEVICEPTR;
            register_resource.pitch = interop.surface_pitch();
            register_resource.resourceToRegister = interop.surface();
        }
        session.registered_input = session
            .api
            .register_resource(handle, &mut register_resource)
            .inspect_err(|error| {
                error!("NvEnc: {error}");
            })?;

        debug!(
            "NvEnc: requested encoded frame size {:.2} kB",
            f64::from(video.bitrate_kbps) / 8.0 / f64::from(video.framerate)
        );
        info!(
            "{}",
            describe_created_encoder(
                session.api.sdk_version().number(),
                &init_params,
                &encode_config,
                &context,
                &params
            )
        );

        Ok(Self {
            session,
            cuda,
            input_texture,
            input_format,
            pixel_format,
            params,
            rfi: ReferenceInvalidation::default(),
            frame_size_logger: FrameSizeLogger::new(),
            _device: device.clone(),
        })
    }

    pub fn input_texture(&self) -> &ID3D11Texture2D {
        &self.input_texture
    }

    pub fn input_format(&self) -> DXGI_FORMAT {
        self.input_format
    }

    pub fn pixel_format(&self) -> PixelFormat {
        self.pixel_format
    }

    pub fn sdk_version(&self) -> SdkVersion {
        self.session.api.sdk_version()
    }

    pub fn width(&self) -> u32 {
        self.params.width
    }

    pub fn height(&self) -> u32 {
        self.params.height
    }

    pub fn reference_frame_invalidation_enabled(&self) -> bool {
        self.params.rfi
    }

    pub fn ref_frames_in_dpb(&self) -> u32 {
        self.params.ref_frames_in_dpb
    }

    pub fn encode_frame(&mut self, frame_index: u64, force_idr: bool) -> Result<EncodedFrame> {
        if let Some(interop) = &self.cuda {
            interop.synchronize().inspect_err(|_| {
                error!("NvEnc: failed to synchronize input buffer");
            })?;
        }
        let session = &self.session;
        let mapped = session
            .api
            .map_input_resource(session.handle, session.registered_input)
            .inspect_err(|error| {
                error!("NvEnc: {error}");
            })?;

        let locked = encode_mapped_input(session, &self.params, &mapped, frame_index, force_idr);

        if let Err(error) = session
            .api
            .unmap_input_resource(session.handle, mapped.mappedResource)
        {
            error!("NvEnc: {error}");
        }

        let locked = locked?;
        let after_ref_frame_invalidation = self.rfi.frame_encoded(frame_index);
        if locked.idr {
            debug!("NvEnc: idr frame {}", locked.frame_index);
        }
        self.frame_size_logger
            .collect_and_log(locked.data.len() as f64 / 1000.0);

        Ok(EncodedFrame {
            data: locked.data,
            frame_index: locked.frame_index,
            idr: locked.idr,
            after_ref_frame_invalidation,
        })
    }

    pub fn invalidate_ref_frames(&mut self, first_frame: u64, last_frame: u64) -> bool {
        let plan = self.rfi.plan(
            first_frame,
            last_frame,
            self.params.rfi,
            self.params.ref_frames_in_dpb,
        );
        match plan {
            InvalidationPlan::AlreadyDone => true,
            InvalidationPlan::Unsupported
            | InvalidationPlan::InvalidRange
            | InvalidationPlan::TooLarge => false,
            InvalidationPlan::Invalidate {
                first_frame,
                last_frame,
            } => {
                for frame in first_frame..=last_frame {
                    if let Err(error) = self
                        .session
                        .api
                        .invalidate_ref_frames(self.session.handle, frame)
                    {
                        error!("NvEnc: invalidating frame {frame} failed: {error}");
                        return false;
                    }
                }
                true
            }
        }
    }
}

fn encode_mapped_input(
    session: &Session,
    params: &EncoderParams,
    mapped: &NV_ENC_MAP_INPUT_RESOURCE,
    frame_index: u64,
    force_idr: bool,
) -> Result<LockedFrame> {
    let async_event = session.async_event_handle();
    let mut pic_params = NV_ENC_PIC_PARAMS {
        version: NV_ENC_PIC_PARAMS_VER,
        inputWidth: params.width,
        inputHeight: params.height,
        encodePicFlags: if force_idr {
            pic_flags_bits(NV_ENC_PIC_FLAGS::NV_ENC_PIC_FLAG_FORCEIDR)
        } else {
            0
        },
        inputTimeStamp: frame_index,
        pictureStruct: NV_ENC_PIC_STRUCT::NV_ENC_PIC_STRUCT_FRAME,
        inputBuffer: mapped.mappedResource,
        bufferFmt: mapped.mappedBufferFmt,
        outputBitstream: session.output_bitstream,
        completionEvent: async_event.map_or(ptr::null_mut(), |event| event.0),
        ..Default::default()
    };

    session
        .api
        .encode_picture(session.handle, &mut pic_params)
        .inspect_err(|error| {
            error!("NvEnc: {error}");
        })?;

    let mut lock_bitstream = NV_ENC_LOCK_BITSTREAM {
        version: NV_ENC_LOCK_BITSTREAM_VER,
        outputBitstream: session.output_bitstream,
        ..Default::default()
    };
    lock_bitstream.set_doNotWait(u32::from(async_event.is_some()));

    if async_event.is_some() && !session.wait_for_async_event(ASYNC_WAIT_TIMEOUT_MS) {
        error!("NvEnc: frame {frame_index} encode wait timeout");
        return Err(NvencError::EncodeTimeout { frame_index });
    }

    session
        .api
        .lock_bitstream(session.handle, &mut lock_bitstream)
        .inspect_err(|error| {
            error!("NvEnc: {error}");
        })?;

    let data = unsafe {
        slice::from_raw_parts(
            lock_bitstream.bitstreamBufferPtr.cast::<u8>(),
            lock_bitstream.bitstreamSizeInBytes as usize,
        )
    }
    .to_vec();
    let locked = LockedFrame {
        data,
        frame_index: lock_bitstream.outputTimeStamp,
        idr: lock_bitstream.pictureType == NV_ENC_PIC_TYPE::NV_ENC_PIC_TYPE_IDR,
    };

    if let Err(error) = session
        .api
        .unlock_bitstream(session.handle, lock_bitstream.outputBitstream)
    {
        error!("NvEnc: {error}");
    }

    Ok(locked)
}
