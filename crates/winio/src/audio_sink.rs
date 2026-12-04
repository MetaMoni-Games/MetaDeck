use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use windows::Win32::Foundation::{E_INVALIDARG, ERROR_NOT_FOUND, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, ERole, ERole_enum_count, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, PKEY_AudioEngine_DeviceFormat, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::System::Variant::{VT_BLOB, VT_LPWSTR};
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, PCWSTR, interface};

use crate::audio_error::AudioError;
use crate::com::ComGuard;
use crate::loopback::{
    CAPTURE_FORMATS, CaptureFormat, SampleFormat, WAVEFORMAT_MASK_STEREO,
    WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS, WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS,
    WAVEFORMAT_MASK_SURROUND71, create_waveformat, waveformat_to_pretty_string,
};

const CLSID_CPOLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const PKEY_DEVICE_DEVICE_DESC: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 2,
};
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};
const PKEY_DEVICE_INTERFACE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x026e516e_b814_414b_83cd_856d6fef4822),
    pid: 2,
};
const STEAM_STREAMING_SPEAKERS: &str = "Steam Streaming Speakers";
const STEAM_VIRTUAL_ADAPTERS: [&str; 2] = [STEAM_STREAMING_SPEAKERS, "Steam Streaming Microphone"];
const VIRTUAL_PREFIX: &str = "virtual-";
const DEFAULT_WANTED_BITS_PER_SAMPLE: u16 = 32;

#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn get_mix_format(&self, device_id: PCWSTR, format: *mut *mut WAVEFORMATEX) -> HRESULT;
    fn get_device_format(
        &self,
        device_id: PCWSTR,
        default: i32,
        format: *mut *mut WAVEFORMATEX,
    ) -> HRESULT;
    fn reset_device_format(&self, device_id: PCWSTR) -> HRESULT;
    fn set_device_format(
        &self,
        device_id: PCWSTR,
        endpoint_format: *mut WAVEFORMATEX,
        mix_format: *mut WAVEFORMATEX,
    ) -> HRESULT;
    fn get_processing_period(
        &self,
        device_id: PCWSTR,
        default: i32,
        default_period: *mut i64,
        minimum_period: *mut i64,
    ) -> HRESULT;
    fn set_processing_period(&self, device_id: PCWSTR, period: *mut i64) -> HRESULT;
    fn get_share_mode(&self, device_id: PCWSTR, mode: *mut c_void) -> HRESULT;
    fn set_share_mode(&self, device_id: PCWSTR, mode: *mut c_void) -> HRESULT;
    fn get_property_value(
        &self,
        device_id: PCWSTR,
        key: *const PROPERTYKEY,
        value: *mut PROPVARIANT,
    ) -> HRESULT;
    fn set_property_value(
        &self,
        device_id: PCWSTR,
        key: *const PROPERTYKEY,
        value: *mut PROPVARIANT,
    ) -> HRESULT;
    fn set_default_endpoint(&self, device_id: PCWSTR, role: ERole) -> HRESULT;
    fn set_endpoint_visibility(&self, device_id: PCWSTR, visible: i32) -> HRESULT;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SinkSettings {
    pub sink: String,
    pub virtual_sink: String,
    pub external_audio: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NullSinks {
    pub stereo: String,
    pub surround51: String,
    pub surround71: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SinkInfo {
    pub host: String,
    pub null: Option<NullSinks>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchField {
    DeviceId,
    DeviceFriendlyName,
    AdapterFriendlyName,
    DeviceDescription,
}

type MatchList = Vec<(MatchField, String)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visibility {
    Hidden,
    Shown,
}

fn match_steam_speakers() -> MatchList {
    vec![(
        MatchField::AdapterFriendlyName,
        STEAM_STREAMING_SPEAKERS.to_owned(),
    )]
}

fn match_all_fields(name: &str) -> MatchList {
    vec![
        (MatchField::DeviceId, name.to_owned()),
        (MatchField::DeviceFriendlyName, name.to_owned()),
        (MatchField::DeviceDescription, name.to_owned()),
        (MatchField::AdapterFriendlyName, name.to_owned()),
    ]
}

pub fn virtual_sink_waveformats(channel_count: u16) -> Vec<WAVEFORMATEXTENSIBLE> {
    let formats: &[(SampleFormat, u32)] = match channel_count {
        2 => &[
            (SampleFormat::S24In32, WAVEFORMAT_MASK_STEREO),
            (SampleFormat::S24, WAVEFORMAT_MASK_STEREO),
            (SampleFormat::S16, WAVEFORMAT_MASK_STEREO),
            (SampleFormat::F32, WAVEFORMAT_MASK_STEREO),
            (SampleFormat::S32, WAVEFORMAT_MASK_STEREO),
        ],
        6 => &[
            (
                SampleFormat::F32,
                WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS,
            ),
            (
                SampleFormat::F32,
                WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS,
            ),
            (
                SampleFormat::S32,
                WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS,
            ),
            (
                SampleFormat::S32,
                WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS,
            ),
            (
                SampleFormat::S24In32,
                WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS,
            ),
            (
                SampleFormat::S24In32,
                WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS,
            ),
            (
                SampleFormat::S24,
                WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS,
            ),
            (
                SampleFormat::S24,
                WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS,
            ),
            (
                SampleFormat::S16,
                WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS,
            ),
            (
                SampleFormat::S16,
                WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS,
            ),
        ],
        8 => &[
            (SampleFormat::F32, WAVEFORMAT_MASK_SURROUND71),
            (SampleFormat::S32, WAVEFORMAT_MASK_SURROUND71),
            (SampleFormat::S24In32, WAVEFORMAT_MASK_SURROUND71),
            (SampleFormat::S24, WAVEFORMAT_MASK_SURROUND71),
            (SampleFormat::S16, WAVEFORMAT_MASK_SURROUND71),
        ],
        _ => &[],
    };
    formats
        .iter()
        .map(|&(sample_format, mask)| create_waveformat(sample_format, channel_count, mask))
        .collect()
}

pub fn virtual_sink_name(format: &CaptureFormat, device_id: &str) -> String {
    format!("{VIRTUAL_PREFIX}{}{device_id}", format.name)
}

pub fn extract_virtual_sink_info(sink: &str) -> Option<(String, &'static CaptureFormat)> {
    let current = sink.strip_prefix(VIRTUAL_PREFIX)?;
    for format in &CAPTURE_FORMATS {
        if let Some(device_id) = current.strip_prefix(format.name) {
            return Some((device_id.to_owned(), format));
        }
    }
    None
}

pub fn select_sink<'a>(
    sink: &'a SinkInfo,
    configured_sink: &'a str,
    channel_count: usize,
    host_audio: bool,
) -> &'a str {
    let mut selected: &str = &sink.host;
    if !configured_sink.is_empty() {
        selected = configured_sink;
    }
    if let Some(null) = &sink.null
        && (!host_audio || selected.is_empty())
    {
        match channel_count {
            2 => selected = &null.stereo,
            6 => selected = &null.surround51,
            8 => selected = &null.surround71,
            _ => {}
        }
    }
    selected
}

fn hex(code: HRESULT) -> String {
    format!("0x{:08x}", code.0 as u32)
}

struct PropVariant(PROPVARIANT);

impl PropVariant {
    fn read(device: &IMMDevice, key: &PROPERTYKEY) -> Option<Self> {
        let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
        let value = unsafe { store.GetValue(key) }.ok()?;
        Some(Self(value))
    }

    fn wide_string(&self) -> Option<String> {
        let inner = unsafe { &self.0.Anonymous.Anonymous };
        if inner.vt != VT_LPWSTR {
            return None;
        }
        let text = unsafe { inner.Anonymous.pwszVal };
        if text.is_null() {
            return None;
        }
        unsafe { text.to_string() }.ok()
    }

    fn valid_bits_per_sample(&self) -> Option<u16> {
        let inner = unsafe { &self.0.Anonymous.Anonymous };
        if inner.vt != VT_BLOB {
            return None;
        }
        let blob = unsafe { inner.Anonymous.blob };
        if blob.pBlobData.is_null() || (blob.cbSize as usize) < size_of::<WAVEFORMATEXTENSIBLE>() {
            return None;
        }
        let format = unsafe { ptr::read_unaligned(blob.pBlobData as *const WAVEFORMATEXTENSIBLE) };
        Some(unsafe { format.Samples.wValidBitsPerSample })
    }
}

impl Drop for PropVariant {
    fn drop(&mut self) {
        let _ = unsafe { PropVariantClear(&mut self.0) };
    }
}

fn device_id(device: &IMMDevice) -> Option<String> {
    let id = unsafe { device.GetId() }.ok()?;
    let text = unsafe { id.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(id.0 as *const c_void)) };
    text
}

fn default_device(device_enum: &IMMDeviceEnumerator) -> Option<IMMDevice> {
    match unsafe { device_enum.GetDefaultAudioEndpoint(eRender, eConsole) } {
        Ok(device) => Some(device),
        Err(error) => {
            tracing::error!(
                "Couldn't get default audio endpoint [{}]",
                hex(error.code())
            );
            None
        }
    }
}

fn wide(text: &str) -> HSTRING {
    HSTRING::from(text)
}

pub struct AudioControl {
    policy: Option<IPolicyConfig>,
    device_enum: IMMDeviceEnumerator,
    settings: SinkSettings,
    assigned_sink: String,
}

unsafe impl Send for AudioControl {}

impl AudioControl {
    pub fn new(settings: SinkSettings) -> Result<Self, AudioError> {
        let policy = if settings.external_audio {
            None
        } else {
            match unsafe {
                CoCreateInstance::<_, IPolicyConfig>(&CLSID_CPOLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
            } {
                Ok(policy) => Some(policy),
                Err(error) => {
                    let text = format!(
                        "Couldn't create audio policy config: [{}]",
                        hex(error.code())
                    );
                    tracing::error!("{text}");
                    return Err(AudioError::CaptureInit(text));
                }
            }
        };
        let device_enum: IMMDeviceEnumerator = match unsafe {
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        } {
            Ok(device_enum) => device_enum,
            Err(error) => {
                let text = format!("Couldn't create Device Enumerator: [{}]", hex(error.code()));
                tracing::error!("{text}");
                return Err(AudioError::CaptureInit(text));
            }
        };
        Ok(Self {
            policy,
            device_enum,
            settings,
            assigned_sink: String::new(),
        })
    }

    pub fn configured_sink(&self) -> &str {
        &self.settings.sink
    }

    pub fn sink_info(&self) -> Option<SinkInfo> {
        if self.settings.external_audio {
            if self.settings.sink.is_empty() {
                tracing::error!("external_audio requires an explicit audio_sink");
                return None;
            }
            return Some(SinkInfo {
                host: self.settings.sink.clone(),
                null: None,
            });
        }

        let device = default_device(&self.device_enum)?;
        let host = device_id(&device)?;

        let match_list = if self.settings.virtual_sink.is_empty() {
            match_steam_speakers()
        } else {
            match_all_fields(&self.settings.virtual_sink)
        };

        let null = match self.find_device_id(&match_list) {
            Some((_, device_id)) => Some(NullSinks {
                stereo: virtual_sink_name(&CAPTURE_FORMATS[0], &device_id),
                surround51: virtual_sink_name(&CAPTURE_FORMATS[1], &device_id),
                surround71: virtual_sink_name(&CAPTURE_FORMATS[2], &device_id),
            }),
            None => {
                if !self.settings.virtual_sink.is_empty() {
                    tracing::warn!(
                        "Couldn't find the specified virtual audio sink {}",
                        self.settings.virtual_sink
                    );
                }
                None
            }
        };

        Some(SinkInfo { host, null })
    }

    fn get_sink_device(&self, sink: &str) -> Option<IMMDevice> {
        let device_id = match extract_virtual_sink_info(sink) {
            Some((device_id, _)) => device_id,
            None => self.find_device_id(&match_all_fields(sink))?.1,
        };
        let device = unsafe { self.device_enum.GetDevice(&wide(&device_id)) }.ok()?;
        let state = unsafe { device.GetState() }.ok()?;
        (state == DEVICE_STATE_ACTIVE).then_some(device)
    }

    pub fn capture_device(&self) -> Result<Option<IMMDevice>, AudioError> {
        let requested_sink = if self.settings.external_audio || self.assigned_sink.is_empty() {
            &self.settings.sink
        } else {
            &self.assigned_sink
        };

        if self.settings.external_audio && requested_sink.is_empty() {
            tracing::error!("external_audio requires an explicit audio_sink");
            return Err(AudioError::CaptureInit(String::from(
                "external_audio requires an explicit audio_sink",
            )));
        }

        if requested_sink.is_empty() {
            return Ok(None);
        }

        match self.get_sink_device(requested_sink) {
            Some(device) => {
                tracing::info!("Capturing audio from sink [{requested_sink}]");
                Ok(Some(device))
            }
            None => {
                let text =
                    format!("Couldn't resolve audio sink [{requested_sink}] to a capture device");
                tracing::error!("{text}");
                Err(AudioError::CaptureInit(text))
            }
        }
    }

    pub fn follows_assigned_virtual_sink(&self) -> bool {
        extract_virtual_sink_info(&self.assigned_sink).is_some() && !self.settings.external_audio
    }

    pub fn reassert_assigned_sink(&mut self) {
        let sink = self.assigned_sink.clone();
        tracing::info!("Resetting sink to [{sink}] after default changed");
        self.set_sink(&sink);
    }

    fn set_format(&self, sink: &str) -> Option<String> {
        if sink.is_empty() {
            return None;
        }

        let Some((device_id, format)) = extract_virtual_sink_info(sink) else {
            return match self.find_device_id(&match_all_fields(sink)) {
                Some((_, device_id)) => Some(device_id),
                None => {
                    tracing::error!("Couldn't find audio sink {sink}");
                    None
                }
            };
        };

        let mut wanted_bits_per_sample = DEFAULT_WANTED_BITS_PER_SAMPLE;
        if let Some(current_default) = default_device(&self.device_enum)
            && let Some(bits) = PropVariant::read(&current_default, &PKEY_AudioEngine_DeviceFormat)
                .and_then(|format| format.valid_bits_per_sample())
        {
            wanted_bits_per_sample = bits;
            tracing::info!(
                "Virtual audio device will use {wanted_bits_per_sample}-bit to match default device"
            );
        }

        let policy = self.policy.as_ref()?;
        let id = wide(&device_id);
        for waveformat in virtual_sink_waveformats(format.channel_count) {
            if unsafe { waveformat.Samples.wValidBitsPerSample } != wanted_bits_per_sample {
                continue;
            }
            let mut copy = waveformat;
            let mut previous = WAVEFORMATEXTENSIBLE::default();
            let status = unsafe {
                policy.set_device_format(
                    PCWSTR(id.as_ptr()),
                    ptr::from_mut(&mut copy).cast::<WAVEFORMATEX>(),
                    ptr::from_mut(&mut previous).cast::<WAVEFORMATEX>(),
                )
            };
            if status.is_ok() {
                tracing::info!(
                    "Changed virtual audio sink format to [{}]",
                    waveformat_to_pretty_string(&waveformat)
                );
                return Some(device_id);
            }
        }

        tracing::error!("Couldn't set virtual audio sink waveformat");
        None
    }

    pub fn set_sink(&mut self, sink: &str) -> bool {
        if self.settings.external_audio {
            return true;
        }

        let Some(device_id) = self.set_format(sink) else {
            return false;
        };
        let Some(policy) = self.policy.as_ref() else {
            return false;
        };

        let id = wide(&device_id);
        let mut failure = 0;
        for role in 0..ERole_enum_count.0 {
            let status = unsafe { policy.set_default_endpoint(PCWSTR(id.as_ptr()), ERole(role)) };
            if status.0 != 0 {
                if status == ERROR_NOT_FOUND.to_hresult() || status == E_INVALIDARG {
                    tracing::warn!("Audio sink not found: {sink}");
                } else {
                    tracing::warn!("Couldn't set [{sink}] to role [{role}]: {}", hex(status));
                }
                failure += 1;
            }
        }

        if failure == 0 {
            self.assigned_sink = sink.to_owned();
        }
        failure == 0
    }

    fn find_device_id(&self, match_list: &MatchList) -> Option<(MatchField, String)> {
        if match_list.is_empty() {
            return None;
        }

        let collection = match unsafe {
            self.device_enum
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
        } {
            Ok(collection) => collection,
            Err(error) => {
                tracing::error!("Couldn't enumerate: [{}]", hex(error.code()));
                return None;
            }
        };

        let count = unsafe { collection.GetCount() }.unwrap_or(0);
        let mut matched: Vec<Option<String>> = vec![None; match_list.len()];
        for index in 0..count {
            let Ok(device) = (unsafe { collection.Item(index) }) else {
                continue;
            };
            let Some(device_id) = device_id(&device) else {
                continue;
            };
            let device_friendly_name = PropVariant::read(&device, &PKEY_DEVICE_FRIENDLY_NAME)
                .and_then(|value| value.wide_string());
            let adapter_friendly_name =
                PropVariant::read(&device, &PKEY_DEVICE_INTERFACE_FRIENDLY_NAME)
                    .and_then(|value| value.wide_string());
            let device_description = PropVariant::read(&device, &PKEY_DEVICE_DEVICE_DESC)
                .and_then(|value| value.wide_string());

            for (slot, (field, wanted)) in matched.iter_mut().zip(match_list) {
                if slot.is_some() {
                    continue;
                }
                let value = match field {
                    MatchField::DeviceId => Some(device_id.as_str()),
                    MatchField::DeviceFriendlyName => device_friendly_name.as_deref(),
                    MatchField::AdapterFriendlyName => adapter_friendly_name.as_deref(),
                    MatchField::DeviceDescription => device_description.as_deref(),
                };
                if value == Some(wanted.as_str()) {
                    *slot = Some(device_id.clone());
                }
            }
        }

        for ((field, _), device_id) in match_list.iter().zip(matched) {
            if let Some(device_id) = device_id {
                return Some((*field, device_id));
            }
        }
        None
    }

    pub(crate) fn steam_virtual_endpoints(&self) -> Vec<String> {
        let Ok(collection) = (unsafe {
            self.device_enum
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
        }) else {
            return Vec::new();
        };
        let count = unsafe { collection.GetCount() }.unwrap_or(0);
        let mut endpoints = Vec::new();
        for index in 0..count {
            let Ok(device) = (unsafe { collection.Item(index) }) else {
                continue;
            };
            let adapter = PropVariant::read(&device, &PKEY_DEVICE_INTERFACE_FRIENDLY_NAME)
                .and_then(|value| value.wide_string());
            if adapter.is_some_and(|name| STEAM_VIRTUAL_ADAPTERS.contains(&name.as_str()))
                && let Some(device_id) = device_id(&device)
            {
                endpoints.push(device_id);
            }
        }
        endpoints
    }

    fn set_visibility(
        policy: &IPolicyConfig,
        device_ids: &[String],
        visibility: Visibility,
    ) -> bool {
        for device_id in device_ids {
            let id = wide(device_id);
            let shown = i32::from(visibility == Visibility::Shown);
            let hr = unsafe { policy.set_endpoint_visibility(PCWSTR(id.as_ptr()), shown) };
            if hr.is_err() {
                if visibility == Visibility::Shown {
                    tracing::warn!("Failed to enable Steam audio device: {}", hex(hr));
                } else {
                    tracing::warn!("Failed to disable Steam audio device: {}", hex(hr));
                }
                return false;
            }
        }
        true
    }

    pub fn reset_default_device(&self) {
        if self.settings.external_audio {
            return;
        }

        let steam_endpoints = self.steam_virtual_endpoints();
        if steam_endpoints.is_empty() {
            return;
        }

        let Some(current_default) = default_device(&self.device_enum) else {
            return;
        };
        let Some(current_id) = device_id(&current_default) else {
            return;
        };
        if !steam_endpoints.contains(&current_id) {
            return;
        }

        let Some(policy) = self.policy.as_ref() else {
            return;
        };
        if !Self::set_visibility(policy, &steam_endpoints, Visibility::Hidden) {
            Self::set_visibility(policy, &steam_endpoints, Visibility::Shown);
            return;
        }

        let new_default = default_device(&self.device_enum);

        if !Self::set_visibility(policy, &steam_endpoints, Visibility::Shown) {
            return;
        }

        let Some(new_default) = new_default else {
            return;
        };
        let Some(new_default_id) = device_id(&new_default) else {
            return;
        };
        let new_id = wide(&new_default_id);
        for role in 0..ERole_enum_count.0 {
            let _ = unsafe { policy.set_default_endpoint(PCWSTR(new_id.as_ptr()), ERole(role)) };
        }

        tracing::info!("Successfully reset default audio device");
    }
}

pub fn reset_default_audio_device(settings: SinkSettings) {
    let _com = ComGuard::new();
    if let Ok(control) = AudioControl::new(settings) {
        control.reset_default_device();
    }
}

pub fn default_render_device_name() -> Option<String> {
    let _com = ComGuard::new();
    let device_enum: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
    let device = default_device(&device_enum)?;
    PropVariant::read(&device, &PKEY_DEVICE_FRIENDLY_NAME).and_then(|value| value.wide_string())
}

pub fn steam_speakers_device_id() -> Option<String> {
    let _com = ComGuard::new();
    let control = AudioControl::new(SinkSettings {
        external_audio: true,
        sink: String::new(),
        virtual_sink: String::new(),
    })
    .ok()?;
    control
        .find_device_id(&match_steam_speakers())
        .map(|(_, device_id)| device_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
    use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;

    fn layout(waveformat: &WAVEFORMATEXTENSIBLE) -> (bool, u16, u16, u32, u16) {
        let sub_format = waveformat.SubFormat;
        (
            sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
            waveformat.Format.wBitsPerSample,
            unsafe { waveformat.Samples.wValidBitsPerSample },
            waveformat.dwChannelMask,
            waveformat.Format.nBlockAlign,
        )
    }

    #[test]
    fn stereo_virtual_formats_prefer_24_bit_like_sunshine() {
        let formats: Vec<_> = virtual_sink_waveformats(2).iter().map(layout).collect();
        assert_eq!(
            formats,
            vec![
                (false, 32, 24, 0x3, 8),
                (false, 24, 24, 0x3, 6),
                (false, 16, 16, 0x3, 4),
                (true, 32, 32, 0x3, 8),
                (false, 32, 32, 0x3, 8),
            ]
        );
        for format in virtual_sink_waveformats(2) {
            assert_eq!({ format.Format.nSamplesPerSec }, 48000);
            assert_eq!({ format.Format.cbSize }, 22);
            let sub_format = format.SubFormat;
            assert!(
                sub_format == KSDATAFORMAT_SUBTYPE_PCM
                    || sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
            );
        }
    }

    #[test]
    fn surround_virtual_formats_follow_the_reference_order() {
        let surround51: Vec<_> = virtual_sink_waveformats(6).iter().map(layout).collect();
        assert_eq!(surround51.len(), 10);
        assert_eq!(surround51[0], (true, 32, 32, 0x3F, 24));
        assert_eq!(surround51[1], (true, 32, 32, 0x60F, 24));
        assert_eq!(surround51[9], (false, 16, 16, 0x60F, 12));
        let surround71: Vec<_> = virtual_sink_waveformats(8).iter().map(layout).collect();
        assert_eq!(surround71.len(), 5);
        assert_eq!(surround71[0], (true, 32, 32, 0x63F, 32));
        assert_eq!(surround71[4], (false, 16, 16, 0x63F, 16));
        assert!(virtual_sink_waveformats(4).is_empty());
    }

    #[test]
    fn virtual_sink_names_round_trip() {
        let id = "{0.0.0.00000000}.{10eef034-4a36-4733-89fb-5bdd0b1b0f9c}";
        for format in &CAPTURE_FORMATS {
            let name = virtual_sink_name(format, id);
            let (device_id, parsed) = extract_virtual_sink_info(&name).expect("virtual sink");
            assert_eq!(device_id, id);
            assert_eq!(parsed, format);
        }
        assert_eq!(
            virtual_sink_name(&CAPTURE_FORMATS[1], id),
            format!("virtual-Surround 5.1{id}")
        );
        assert!(extract_virtual_sink_info(id).is_none());
        assert!(extract_virtual_sink_info("virtual-Mono{x}").is_none());
    }

    #[test]
    fn sink_selection_follows_the_capture_priority() {
        let with_null = SinkInfo {
            host: String::from("host"),
            null: Some(NullSinks {
                stereo: String::from("null-2"),
                surround51: String::from("null-6"),
                surround71: String::from("null-8"),
            }),
        };
        assert_eq!(select_sink(&with_null, "", 2, false), "null-2");
        assert_eq!(select_sink(&with_null, "", 6, false), "null-6");
        assert_eq!(select_sink(&with_null, "", 8, false), "null-8");
        assert_eq!(select_sink(&with_null, "", 4, false), "host");
        assert_eq!(select_sink(&with_null, "", 2, true), "host");
        assert_eq!(select_sink(&with_null, "configured", 2, true), "configured");
        assert_eq!(select_sink(&with_null, "configured", 2, false), "null-2");

        let without_null = SinkInfo {
            host: String::from("host"),
            null: None,
        };
        assert_eq!(select_sink(&without_null, "", 2, false), "host");
        assert_eq!(
            select_sink(&without_null, "configured", 2, false),
            "configured"
        );

        let empty_host = SinkInfo {
            host: String::new(),
            null: with_null.null.clone(),
        };
        assert_eq!(select_sink(&empty_host, "", 2, true), "null-2");
    }

    #[test]
    fn steam_streaming_speakers_are_found_on_this_pc() {
        let device_id = steam_speakers_device_id().expect("Steam Streaming Speakers endpoint");
        assert!(device_id.starts_with("{0.0.0.00000000}."));
    }

    #[test]
    fn sink_info_reports_the_default_device_and_the_steam_virtual_sinks() {
        let _com = ComGuard::new();
        let control = AudioControl::new(SinkSettings::default()).expect("audio control");
        let info = control.sink_info().expect("sink info");
        assert!(info.host.starts_with("{0.0.0.00000000}."));
        let null = info.null.expect("Steam Streaming Speakers");
        let steam = steam_speakers_device_id().expect("Steam Streaming Speakers endpoint");
        assert_eq!(null.stereo, format!("virtual-Stereo{steam}"));
        assert_eq!(null.surround51, format!("virtual-Surround 5.1{steam}"));
        assert_eq!(null.surround71, format!("virtual-Surround 7.1{steam}"));
        assert!(control.get_sink_device(&null.stereo).is_some());
        assert!(control.get_sink_device(&info.host).is_some());
    }
}
