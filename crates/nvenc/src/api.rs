use std::ffi::c_void;
use std::ptr;

use tracing::{debug, info, warn};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::core::Interface;

use crate::bindings::{
    GUID, NV_ENC_CAPS, NV_ENC_CAPS_PARAM, NV_ENC_CAPS_PARAM_VER, NV_ENC_CONFIG, NV_ENC_CONFIG_VER,
    NV_ENC_CREATE_BITSTREAM_BUFFER, NV_ENC_CREATE_BITSTREAM_BUFFER_VER, NV_ENC_DEVICE_TYPE,
    NV_ENC_EVENT_PARAMS, NV_ENC_EVENT_PARAMS_VER, NV_ENC_INITIALIZE_PARAMS, NV_ENC_INPUT_PTR,
    NV_ENC_LOCK_BITSTREAM, NV_ENC_MAP_INPUT_RESOURCE, NV_ENC_MAP_INPUT_RESOURCE_VER,
    NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS, NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER,
    NV_ENC_OUTPUT_PTR, NV_ENC_PIC_PARAMS, NV_ENC_PRESET_CONFIG, NV_ENC_PRESET_CONFIG_VER,
    NV_ENC_REGISTER_RESOURCE, NV_ENC_REGISTERED_PTR, NV_ENC_TUNING_INFO,
    NV_ENCODE_API_FUNCTION_LIST, NVENCAPI_VERSION, NVENCSTATUS,
};
use crate::error::{NvencError, NvencStatus, Result};
use crate::library::{LIBRARY_NAME, Library};
use crate::version::{BUNDLED_SDK_VERSION, MINIMUM_DRIVER_VERSION, SdkVersion, select_sdk_version};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EncoderHandle(*mut c_void);

impl EncoderHandle {
    pub(crate) fn is_null(self) -> bool {
        self.0.is_null()
    }
}

pub(crate) struct Api {
    functions: Box<NV_ENCODE_API_FUNCTION_LIST>,
    sdk_version: SdkVersion,
    _library: Library,
}

fn check(call: &'static str, status: NVENCSTATUS) -> Result<()> {
    if status == NVENCSTATUS::NV_ENC_SUCCESS {
        Ok(())
    } else {
        Err(NvencError::Api {
            call,
            status: NvencStatus(status),
        })
    }
}

fn validate_function_list(functions: &NV_ENCODE_API_FUNCTION_LIST) -> Result<()> {
    let required = [
        (
            functions.nvEncOpenEncodeSessionEx.is_some(),
            "nvEncOpenEncodeSessionEx",
        ),
        (
            functions.nvEncGetEncodeGUIDCount.is_some(),
            "nvEncGetEncodeGUIDCount",
        ),
        (
            functions.nvEncGetEncodeGUIDs.is_some(),
            "nvEncGetEncodeGUIDs",
        ),
        (functions.nvEncGetEncodeCaps.is_some(), "nvEncGetEncodeCaps"),
        (
            functions.nvEncGetEncodePresetConfigEx.is_some(),
            "nvEncGetEncodePresetConfigEx",
        ),
        (
            functions.nvEncInitializeEncoder.is_some(),
            "nvEncInitializeEncoder",
        ),
        (
            functions.nvEncCreateBitstreamBuffer.is_some(),
            "nvEncCreateBitstreamBuffer",
        ),
        (
            functions.nvEncDestroyBitstreamBuffer.is_some(),
            "nvEncDestroyBitstreamBuffer",
        ),
        (
            functions.nvEncRegisterAsyncEvent.is_some(),
            "nvEncRegisterAsyncEvent",
        ),
        (
            functions.nvEncUnregisterAsyncEvent.is_some(),
            "nvEncUnregisterAsyncEvent",
        ),
        (
            functions.nvEncRegisterResource.is_some(),
            "nvEncRegisterResource",
        ),
        (
            functions.nvEncUnregisterResource.is_some(),
            "nvEncUnregisterResource",
        ),
        (
            functions.nvEncMapInputResource.is_some(),
            "nvEncMapInputResource",
        ),
        (
            functions.nvEncUnmapInputResource.is_some(),
            "nvEncUnmapInputResource",
        ),
        (functions.nvEncEncodePicture.is_some(), "nvEncEncodePicture"),
        (functions.nvEncLockBitstream.is_some(), "nvEncLockBitstream"),
        (
            functions.nvEncUnlockBitstream.is_some(),
            "nvEncUnlockBitstream",
        ),
        (
            functions.nvEncInvalidateRefFrames.is_some(),
            "nvEncInvalidateRefFrames",
        ),
        (
            functions.nvEncDestroyEncoder.is_some(),
            "nvEncDestroyEncoder",
        ),
    ];
    for (present, function) in required {
        if !present {
            return Err(NvencError::MissingFunction { function });
        }
    }
    Ok(())
}

impl Api {
    pub(crate) fn load() -> Result<Self> {
        let library = match Library::open() {
            Ok(library) => library,
            Err(error) => {
                debug!("NvEnc: Couldn't load NvEnc library {LIBRARY_NAME}");
                return Err(error);
            }
        };

        let max_version = library.max_supported_version()?;
        let sdk_version = select_sdk_version(max_version);
        match sdk_version {
            SdkVersion::Unsupported => {
                warn!("NvEnc: minimum required driver version is {MINIMUM_DRIVER_VERSION}");
                return Err(NvencError::DriverTooOld {
                    driver_version: max_version,
                    minimum_driver: MINIMUM_DRIVER_VERSION,
                });
            }
            selected if selected.number() != BUNDLED_SDK_VERSION => {
                return Err(NvencError::SdkNotBundled {
                    selected: selected.number(),
                    bundled: BUNDLED_SDK_VERSION,
                });
            }
            _ => {}
        }

        let functions = library.create_instance()?;
        validate_function_list(&functions)?;
        info!(
            "NvEnc: driver supports NVENC API {}.{}, using SDK {}",
            max_version / 100,
            max_version % 100,
            sdk_version.number()
        );
        Ok(Self {
            functions,
            sdk_version,
            _library: library,
        })
    }

    pub(crate) fn sdk_version(&self) -> SdkVersion {
        self.sdk_version
    }

    pub(crate) fn open_session_ex(&self, device: &ID3D11Device) -> Result<EncoderHandle> {
        self.open_session(
            NV_ENC_DEVICE_TYPE::NV_ENC_DEVICE_TYPE_DIRECTX,
            device.as_raw(),
        )
    }

    pub(crate) fn open_session_cuda(&self, context: *mut c_void) -> Result<EncoderHandle> {
        self.open_session(NV_ENC_DEVICE_TYPE::NV_ENC_DEVICE_TYPE_CUDA, context)
    }

    fn open_session(
        &self,
        device_type: NV_ENC_DEVICE_TYPE,
        device: *mut c_void,
    ) -> Result<EncoderHandle> {
        let mut params = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS {
            version: NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER,
            deviceType: device_type,
            device,
            apiVersion: NVENCAPI_VERSION,
            ..Default::default()
        };
        let mut encoder: *mut c_void = ptr::null_mut();
        let open = self
            .functions
            .nvEncOpenEncodeSessionEx
            .expect("function list was validated when the API was loaded");
        let status = unsafe { open(&mut params, &mut encoder) };
        let handle = EncoderHandle(encoder);
        if let Err(error) = check("NvEncOpenEncodeSessionEx", status) {
            if !handle.is_null()
                && let Err(destroy_error) = self.destroy_encoder(handle)
            {
                tracing::error!("NvEnc: {destroy_error}");
            }
            return Err(error);
        }
        Ok(handle)
    }

    pub(crate) fn encode_guids(&self, encoder: EncoderHandle) -> Result<Vec<GUID>> {
        let get_count = self
            .functions
            .nvEncGetEncodeGUIDCount
            .expect("function list was validated when the API was loaded");
        let get_guids = self
            .functions
            .nvEncGetEncodeGUIDs
            .expect("function list was validated when the API was loaded");
        let mut count: u32 = 0;
        check("NvEncGetEncodeGUIDCount", unsafe {
            get_count(encoder.0, &mut count)
        })?;
        let mut guids: Vec<GUID> = vec![GUID::default(); count as usize];
        let array_size = count;
        check("NvEncGetEncodeGUIDs", unsafe {
            get_guids(encoder.0, guids.as_mut_ptr(), array_size, &mut count)
        })?;
        guids.truncate(count as usize);
        Ok(guids)
    }

    pub(crate) fn encode_cap(&self, encoder: EncoderHandle, guid: GUID, cap: NV_ENC_CAPS) -> i32 {
        let get_caps = self
            .functions
            .nvEncGetEncodeCaps
            .expect("function list was validated when the API was loaded");
        let mut param = NV_ENC_CAPS_PARAM {
            version: NV_ENC_CAPS_PARAM_VER,
            capsToQuery: cap,
            ..Default::default()
        };
        let mut value: i32 = 0;
        let status = unsafe { get_caps(encoder.0, guid, &mut param, &mut value) };
        if status == NVENCSTATUS::NV_ENC_SUCCESS {
            value
        } else {
            0
        }
    }

    pub(crate) fn preset_config_ex(
        &self,
        encoder: EncoderHandle,
        encode_guid: GUID,
        preset_guid: GUID,
        tuning_info: NV_ENC_TUNING_INFO,
    ) -> Result<Box<NV_ENC_PRESET_CONFIG>> {
        let get_preset = self
            .functions
            .nvEncGetEncodePresetConfigEx
            .expect("function list was validated when the API was loaded");
        let mut preset_config = Box::new(NV_ENC_PRESET_CONFIG {
            version: NV_ENC_PRESET_CONFIG_VER,
            presetCfg: NV_ENC_CONFIG {
                version: NV_ENC_CONFIG_VER,
                ..Default::default()
            },
            ..Default::default()
        });
        let status = unsafe {
            get_preset(
                encoder.0,
                encode_guid,
                preset_guid,
                tuning_info,
                &mut *preset_config,
            )
        };
        check("NvEncGetEncodePresetConfigEx", status)?;
        Ok(preset_config)
    }

    pub(crate) fn initialize_encoder(
        &self,
        encoder: EncoderHandle,
        params: &mut NV_ENC_INITIALIZE_PARAMS,
    ) -> Result<()> {
        let initialize = self
            .functions
            .nvEncInitializeEncoder
            .expect("function list was validated when the API was loaded");
        check("NvEncInitializeEncoder", unsafe {
            initialize(encoder.0, params)
        })
    }

    pub(crate) fn register_async_event(&self, encoder: EncoderHandle, event: HANDLE) -> Result<()> {
        let register = self
            .functions
            .nvEncRegisterAsyncEvent
            .expect("function list was validated when the API was loaded");
        let mut params = NV_ENC_EVENT_PARAMS {
            version: NV_ENC_EVENT_PARAMS_VER,
            completionEvent: event.0,
            ..Default::default()
        };
        check("NvEncRegisterAsyncEvent", unsafe {
            register(encoder.0, &mut params)
        })
    }

    pub(crate) fn unregister_async_event(
        &self,
        encoder: EncoderHandle,
        event: HANDLE,
    ) -> Result<()> {
        let unregister = self
            .functions
            .nvEncUnregisterAsyncEvent
            .expect("function list was validated when the API was loaded");
        let mut params = NV_ENC_EVENT_PARAMS {
            version: NV_ENC_EVENT_PARAMS_VER,
            completionEvent: event.0,
            ..Default::default()
        };
        check("NvEncUnregisterAsyncEvent", unsafe {
            unregister(encoder.0, &mut params)
        })
    }

    pub(crate) fn create_bitstream_buffer(
        &self,
        encoder: EncoderHandle,
    ) -> Result<NV_ENC_OUTPUT_PTR> {
        let create = self
            .functions
            .nvEncCreateBitstreamBuffer
            .expect("function list was validated when the API was loaded");
        let mut params = NV_ENC_CREATE_BITSTREAM_BUFFER {
            version: NV_ENC_CREATE_BITSTREAM_BUFFER_VER,
            ..Default::default()
        };
        check("NvEncCreateBitstreamBuffer", unsafe {
            create(encoder.0, &mut params)
        })?;
        Ok(params.bitstreamBuffer)
    }

    pub(crate) fn destroy_bitstream_buffer(
        &self,
        encoder: EncoderHandle,
        bitstream: NV_ENC_OUTPUT_PTR,
    ) -> Result<()> {
        let destroy = self
            .functions
            .nvEncDestroyBitstreamBuffer
            .expect("function list was validated when the API was loaded");
        check("NvEncDestroyBitstreamBuffer", unsafe {
            destroy(encoder.0, bitstream)
        })
    }

    pub(crate) fn register_resource(
        &self,
        encoder: EncoderHandle,
        params: &mut NV_ENC_REGISTER_RESOURCE,
    ) -> Result<NV_ENC_REGISTERED_PTR> {
        let register = self
            .functions
            .nvEncRegisterResource
            .expect("function list was validated when the API was loaded");
        check("NvEncRegisterResource", unsafe {
            register(encoder.0, params)
        })?;
        Ok(params.registeredResource)
    }

    pub(crate) fn unregister_resource(
        &self,
        encoder: EncoderHandle,
        registered: NV_ENC_REGISTERED_PTR,
    ) -> Result<()> {
        let unregister = self
            .functions
            .nvEncUnregisterResource
            .expect("function list was validated when the API was loaded");
        check("NvEncUnregisterResource", unsafe {
            unregister(encoder.0, registered)
        })
    }

    pub(crate) fn map_input_resource(
        &self,
        encoder: EncoderHandle,
        registered: NV_ENC_REGISTERED_PTR,
    ) -> Result<NV_ENC_MAP_INPUT_RESOURCE> {
        let map = self
            .functions
            .nvEncMapInputResource
            .expect("function list was validated when the API was loaded");
        let mut params = NV_ENC_MAP_INPUT_RESOURCE {
            version: NV_ENC_MAP_INPUT_RESOURCE_VER,
            registeredResource: registered,
            ..Default::default()
        };
        check("NvEncMapInputResource", unsafe {
            map(encoder.0, &mut params)
        })?;
        Ok(params)
    }

    pub(crate) fn unmap_input_resource(
        &self,
        encoder: EncoderHandle,
        mapped: NV_ENC_INPUT_PTR,
    ) -> Result<()> {
        let unmap = self
            .functions
            .nvEncUnmapInputResource
            .expect("function list was validated when the API was loaded");
        check("NvEncUnmapInputResource", unsafe {
            unmap(encoder.0, mapped)
        })
    }

    pub(crate) fn encode_picture(
        &self,
        encoder: EncoderHandle,
        params: &mut NV_ENC_PIC_PARAMS,
    ) -> Result<()> {
        let encode = self
            .functions
            .nvEncEncodePicture
            .expect("function list was validated when the API was loaded");
        check("NvEncEncodePicture", unsafe { encode(encoder.0, params) })
    }

    pub(crate) fn lock_bitstream(
        &self,
        encoder: EncoderHandle,
        params: &mut NV_ENC_LOCK_BITSTREAM,
    ) -> Result<()> {
        let lock = self
            .functions
            .nvEncLockBitstream
            .expect("function list was validated when the API was loaded");
        check("NvEncLockBitstream", unsafe { lock(encoder.0, params) })
    }

    pub(crate) fn unlock_bitstream(
        &self,
        encoder: EncoderHandle,
        bitstream: NV_ENC_OUTPUT_PTR,
    ) -> Result<()> {
        let unlock = self
            .functions
            .nvEncUnlockBitstream
            .expect("function list was validated when the API was loaded");
        check("NvEncUnlockBitstream", unsafe {
            unlock(encoder.0, bitstream)
        })
    }

    pub(crate) fn invalidate_ref_frames(
        &self,
        encoder: EncoderHandle,
        frame_timestamp: u64,
    ) -> Result<()> {
        let invalidate = self
            .functions
            .nvEncInvalidateRefFrames
            .expect("function list was validated when the API was loaded");
        check("NvEncInvalidateRefFrames", unsafe {
            invalidate(encoder.0, frame_timestamp)
        })
    }

    pub(crate) fn destroy_encoder(&self, encoder: EncoderHandle) -> Result<()> {
        let destroy = self
            .functions
            .nvEncDestroyEncoder
            .expect("function list was validated when the API was loaded");
        check("NvEncDestroyEncoder", unsafe { destroy(encoder.0) })
    }
}
