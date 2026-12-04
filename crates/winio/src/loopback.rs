use std::mem::size_of;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE, EDataFlow,
    ERole, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
use windows::Win32::Media::KernelStreaming::{
    SPEAKER_BACK_LEFT, SPEAKER_BACK_RIGHT, SPEAKER_FRONT_CENTER, SPEAKER_FRONT_LEFT,
    SPEAKER_FRONT_RIGHT, SPEAKER_LOW_FREQUENCY, SPEAKER_SIDE_LEFT, SPEAKER_SIDE_RIGHT,
    WAVE_FORMAT_EXTENSIBLE,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    WaitForSingleObjectEx,
};
use windows::core::{GUID, PCWSTR, implement, w};

use crate::audio_config::SAMPLE_RATE;
use crate::audio_error::AudioError;
use crate::com::ComGuard;
use crate::sample_buffer::{AppendOutcome, PacketContent, SampleBuffer};

pub type DefaultDeviceChanged = Box<dyn FnMut()>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    F32,
    S32,
    S24In32,
    S24,
    S16,
}

impl SampleFormat {
    fn layout(self) -> (GUID, u16, u16) {
        match self {
            Self::F32 => (KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, 32, 32),
            Self::S32 => (KSDATAFORMAT_SUBTYPE_PCM, 32, 32),
            Self::S24In32 => (KSDATAFORMAT_SUBTYPE_PCM, 32, 24),
            Self::S24 => (KSDATAFORMAT_SUBTYPE_PCM, 24, 24),
            Self::S16 => (KSDATAFORMAT_SUBTYPE_PCM, 16, 16),
        }
    }
}

pub const WAVEFORMAT_MASK_STEREO: u32 = SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT;

pub const WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS: u32 = SPEAKER_FRONT_LEFT
    | SPEAKER_FRONT_RIGHT
    | SPEAKER_FRONT_CENTER
    | SPEAKER_LOW_FREQUENCY
    | SPEAKER_BACK_LEFT
    | SPEAKER_BACK_RIGHT;

pub const WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS: u32 = SPEAKER_FRONT_LEFT
    | SPEAKER_FRONT_RIGHT
    | SPEAKER_FRONT_CENTER
    | SPEAKER_LOW_FREQUENCY
    | SPEAKER_SIDE_LEFT
    | SPEAKER_SIDE_RIGHT;

pub const WAVEFORMAT_MASK_SURROUND71: u32 = SPEAKER_FRONT_LEFT
    | SPEAKER_FRONT_RIGHT
    | SPEAKER_FRONT_CENTER
    | SPEAKER_LOW_FREQUENCY
    | SPEAKER_BACK_LEFT
    | SPEAKER_BACK_RIGHT
    | SPEAKER_SIDE_LEFT
    | SPEAKER_SIDE_RIGHT;

const EXTENSIBLE_MIN_CB_SIZE: u16 = 22;
const SILENT_FLAG: u32 = AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureFormat {
    pub channel_count: u16,
    pub name: &'static str,
    pub channel_mask: u32,
}

pub const CAPTURE_FORMATS: [CaptureFormat; 3] = [
    CaptureFormat {
        channel_count: 2,
        name: "Stereo",
        channel_mask: WAVEFORMAT_MASK_STEREO,
    },
    CaptureFormat {
        channel_count: 6,
        name: "Surround 5.1",
        channel_mask: WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS,
    },
    CaptureFormat {
        channel_count: 8,
        name: "Surround 7.1",
        channel_mask: WAVEFORMAT_MASK_SURROUND71,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureStatus {
    Ok,
    Timeout,
    Reinit,
    Error,
}

pub fn create_waveformat(
    sample_format: SampleFormat,
    channel_count: u16,
    channel_mask: u32,
) -> WAVEFORMATEXTENSIBLE {
    let (sub_format, bits_per_sample, valid_bits_per_sample) = sample_format.layout();
    let block_align = channel_count * bits_per_sample / 8;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: channel_count,
            nSamplesPerSec: SAMPLE_RATE as u32,
            nAvgBytesPerSec: SAMPLE_RATE as u32 * u32::from(block_align),
            nBlockAlign: block_align,
            wBitsPerSample: bits_per_sample,
            cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: valid_bits_per_sample,
        },
        dwChannelMask: channel_mask,
        SubFormat: sub_format,
    }
}

pub fn capture_waveformat(channel_count: u16, channel_mask: u32) -> WAVEFORMATEXTENSIBLE {
    create_waveformat(SampleFormat::F32, channel_count, channel_mask)
}

pub fn waveformat_to_pretty_string(waveformat: &WAVEFORMATEXTENSIBLE) -> String {
    let sub_format = waveformat.SubFormat;
    let valid_bits = unsafe { waveformat.Samples.wValidBitsPerSample };
    let sample_rate = waveformat.Format.nSamplesPerSec;
    let channel_count = waveformat.Format.nChannels;
    let channel_mask = waveformat.dwChannelMask;

    let kind = if sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
        "F"
    } else if sub_format == KSDATAFORMAT_SUBTYPE_PCM {
        "S"
    } else {
        "UNKNOWN"
    };
    let layout = match channel_mask {
        WAVEFORMAT_MASK_STEREO => String::from("2.0"),
        WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS => String::from("5.1"),
        WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS => String::from("5.1 (sidespeakers)"),
        WAVEFORMAT_MASK_SURROUND71 => String::from("7.1"),
        _ => format!("{channel_count} channels (unrecognized)"),
    };
    format!("{kind}{valid_bits} {sample_rate} {layout}")
}

fn hex(error: &windows::core::Error) -> String {
    format!("0x{:08x}", error.code().0 as u32)
}

fn capture_init_error(message: &str, error: &windows::core::Error) -> AudioError {
    let text = format!("{message} [{}]", hex(error));
    tracing::error!("{}", text);
    AudioError::CaptureInit(text)
}

struct OwnedEvent(HANDLE);

impl Drop for OwnedEvent {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[implement(IMMNotificationClient)]
struct DeviceNotification {
    render_device_changed: Arc<AtomicBool>,
}

impl IMMNotificationClient_Impl for DeviceNotification_Impl {
    fn OnDeviceStateChanged(
        &self,
        _device_id: &PCWSTR,
        _new_state: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _device_id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _device_id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        _role: ERole,
        _default_device_id: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eRender {
            self.render_device_changed.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _device_id: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

fn make_audio_client(device: &IMMDevice, format: &CaptureFormat) -> Option<IAudioClient> {
    let audio_client: IAudioClient = match unsafe { device.Activate(CLSCTX_ALL, None) } {
        Ok(client) => client,
        Err(error) => {
            tracing::error!("Couldn't activate Device: [{}]", hex(&error));
            return None;
        }
    };

    let mut waveformat = capture_waveformat(format.channel_count, format.channel_mask);

    match unsafe { audio_client.GetMixFormat() } {
        Ok(mixer_format) => {
            let mixer_channels = unsafe { (*mixer_format).nChannels };
            let mixer_tag = unsafe { (*mixer_format).wFormatTag };
            let mixer_cb_size = unsafe { (*mixer_format).cbSize };
            let mixer_bits = unsafe { (*mixer_format).wBitsPerSample };
            let mixer_rate = unsafe { (*mixer_format).nSamplesPerSec };

            if mixer_channels == format.channel_count
                && u32::from(mixer_tag) == WAVE_FORMAT_EXTENSIBLE
                && mixer_cb_size >= EXTENSIBLE_MIN_CB_SIZE
            {
                let extensible =
                    unsafe { ptr::read_unaligned(mixer_format as *const WAVEFORMATEXTENSIBLE) };
                waveformat.dwChannelMask = extensible.dwChannelMask;
            }

            let resampling = if mixer_rate != SAMPLE_RATE as u32 {
                "will be resampled to 48000 by Windows"
            } else {
                "no resampling needed"
            };
            tracing::info!(
                "Audio mixer format is {}-bit, {} Hz, {}",
                mixer_bits,
                mixer_rate,
                resampling
            );

            unsafe { CoTaskMemFree(Some(mixer_format as *const _)) };
        }
        Err(error) => {
            tracing::error!(
                "Couldn't get mix format for audio device: [{}]",
                hex(&error)
            );
            return None;
        }
    }

    let stream_flags = AUDCLNT_STREAMFLAGS_LOOPBACK
        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let initialized = unsafe {
        audio_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            stream_flags,
            0,
            0,
            &waveformat as *const WAVEFORMATEXTENSIBLE as *const WAVEFORMATEX,
            None,
        )
    };
    if let Err(error) = initialized {
        tracing::error!(
            "Couldn't initialize audio client for [{}]: [{}]",
            format.name,
            hex(&error)
        );
        return None;
    }

    tracing::info!(
        "Audio capture format is [{}]",
        waveformat_to_pretty_string(&waveformat)
    );
    Some(audio_client)
}

pub struct LoopbackCapture {
    audio_event: OwnedEvent,
    enumerator: IMMDeviceEnumerator,
    notification: IMMNotificationClient,
    render_device_changed: Arc<AtomicBool>,
    audio_client: IAudioClient,
    capture: IAudioCaptureClient,
    default_latency_ms: u32,
    samples: SampleBuffer,
    scratch: Vec<f32>,
    channels: usize,
    continuous_audio: bool,
    follows_default_device: bool,
    on_default_changed: Option<DefaultDeviceChanged>,
    mmcss_task: Option<HANDLE>,
    _com: ComGuard,
}

impl LoopbackCapture {
    pub fn open(
        frame_size: usize,
        channels: usize,
        continuous_audio: bool,
        capture_device: Option<IMMDevice>,
        on_default_changed: Option<DefaultDeviceChanged>,
    ) -> Result<Self, AudioError> {
        let com = ComGuard::new();

        let audio_event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map(OwnedEvent)
            .map_err(|error| capture_init_error("Couldn't create Event handle", &error))?;

        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|error| capture_init_error("Couldn't create Device Enumerator", &error))?;

        let render_device_changed = Arc::new(AtomicBool::new(false));
        let notification: IMMNotificationClient = DeviceNotification {
            render_device_changed: Arc::clone(&render_device_changed),
        }
        .into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&notification) }.map_err(
            |error| capture_init_error("Couldn't register endpoint notification", &error),
        )?;

        let follows_default_device = capture_device.is_none();
        let device = match capture_device {
            Some(device) => Ok(device),
            None => unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
                .map_err(|error| capture_init_error("Couldn't get default audio endpoint", &error)),
        };
        let device = match device {
            Ok(device) => device,
            Err(error) => {
                let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&notification) };
                return Err(error);
            }
        };

        let mut selected: Option<IAudioClient> = None;
        for format in &CAPTURE_FORMATS {
            if usize::from(format.channel_count) != channels {
                tracing::debug!(
                    "Skipping audio format [{}] with channel count [{} != {}]",
                    format.name,
                    format.channel_count,
                    channels
                );
                continue;
            }
            tracing::debug!("Trying audio format [{}]", format.name);
            selected = make_audio_client(&device, format);
            if selected.is_some() {
                tracing::debug!("Found audio format [{}]", format.name);
                break;
            }
        }
        let Some(audio_client) = selected else {
            let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&notification) };
            tracing::error!("Couldn't find supported format for audio");
            return Err(AudioError::CaptureInit(String::from(
                "Couldn't find supported format for audio",
            )));
        };

        let capture_client = match unsafe { audio_client.GetService::<IAudioCaptureClient>() } {
            Ok(client) => client,
            Err(error) => {
                let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&notification) };
                return Err(capture_init_error(
                    "Couldn't initialize audio capture client",
                    &error,
                ));
            }
        };

        let mut capture = Self {
            audio_event,
            enumerator,
            notification,
            render_device_changed,
            capture: capture_client,
            audio_client,
            default_latency_ms: 0,
            samples: SampleBuffer::new(0, frame_size, channels),
            scratch: Vec::new(),
            channels,
            continuous_audio,
            follows_default_device,
            on_default_changed,
            mmcss_task: None,
            _com: com,
        };
        capture.start(frame_size)?;
        Ok(capture)
    }

    fn start(&mut self, frame_size: usize) -> Result<(), AudioError> {
        let mut default_period: i64 = 0;
        let _ = unsafe {
            self.audio_client
                .GetDevicePeriod(Some(&mut default_period), None)
        };
        self.default_latency_ms = (default_period / 1000) as u32;

        let frames = unsafe { self.audio_client.GetBufferSize() }.map_err(|error| {
            capture_init_error("Couldn't acquire the number of audio frames", &error)
        })? as usize;
        self.samples = SampleBuffer::new(frames, frame_size, self.channels);

        unsafe { self.audio_client.SetEventHandle(self.audio_event.0) }
            .map_err(|error| capture_init_error("Couldn't set event handle", &error))?;

        let mut task_index: u32 = 0;
        match unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index) } {
            Ok(handle) => self.mmcss_task = Some(handle),
            Err(error) => tracing::error!(
                "Couldn't associate audio capture thread with Pro Audio MMCSS task [{}]",
                hex(&error)
            ),
        }

        unsafe { self.audio_client.Start() }
            .map_err(|error| capture_init_error("Couldn't start recording", &error))?;
        Ok(())
    }

    pub fn default_latency_ms(&self) -> u32 {
        self.default_latency_ms
    }

    pub fn sample(&mut self, out: &mut [f32]) -> CaptureStatus {
        let sample_size = out.len();
        while self.samples.filled() < sample_size {
            let status = self.fill_buffer();
            if status == CaptureStatus::Timeout && self.continuous_audio {
                self.samples.append_silence(sample_size);
            } else if status != CaptureStatus::Ok {
                return status;
            }
        }
        let taken = self.samples.take_frame(out);
        debug_assert!(
            taken,
            "buffer holds at least one frame after the refill loop"
        );
        CaptureStatus::Ok
    }

    fn fill_buffer(&mut self) -> CaptureStatus {
        if self.render_device_changed.swap(false, Ordering::SeqCst) {
            if let Some(callback) = self.on_default_changed.as_mut() {
                callback();
            }
            if self.follows_default_device {
                return CaptureStatus::Reinit;
            }
        }

        let wait =
            unsafe { WaitForSingleObjectEx(self.audio_event.0, self.default_latency_ms, false) };
        if wait == WAIT_TIMEOUT {
            return CaptureStatus::Timeout;
        }
        if wait != WAIT_OBJECT_0 {
            tracing::error!("Couldn't wait for audio event: [0x{:08x}]", wait.0);
            return CaptureStatus::Error;
        }

        let mut next_packet = unsafe { self.capture.GetNextPacketSize() };
        while let Ok(packet_size) = next_packet {
            if packet_size == 0 {
                break;
            }

            let mut data: *mut u8 = ptr::null_mut();
            let mut frames: u32 = 0;
            let mut flags: u32 = 0;
            let buffer = unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
            };
            if let Err(error) = buffer {
                if error.code() == AUDCLNT_E_DEVICE_INVALIDATED {
                    return CaptureStatus::Reinit;
                }
                tracing::error!("Couldn't capture audio [{}]", hex(&error));
                return CaptureStatus::Error;
            }

            let wanted = frames as usize * self.channels;
            let outcome = if flags & SILENT_FLAG != 0 {
                self.samples.append(wanted, PacketContent::Silent)
            } else {
                let free = self.samples.capacity() - self.samples.filled();
                let count = free.min(wanted);
                self.scratch.resize(count, 0.0);
                unsafe {
                    ptr::copy_nonoverlapping(
                        data as *const u8,
                        self.scratch.as_mut_ptr() as *mut u8,
                        count * size_of::<f32>(),
                    );
                }
                let scratch = std::mem::take(&mut self.scratch);
                let outcome = self.samples.append(wanted, PacketContent::Audio(&scratch));
                self.scratch = scratch;
                outcome
            };
            if outcome == AppendOutcome::Overflow {
                tracing::warn!("Audio capture buffer overflow");
            }

            let _ = unsafe { self.capture.ReleaseBuffer(frames) };
            next_packet = unsafe { self.capture.GetNextPacketSize() };
        }

        match next_packet {
            Ok(_) => CaptureStatus::Ok,
            Err(error) if error.code() == AUDCLNT_E_DEVICE_INVALIDATED => CaptureStatus::Reinit,
            Err(_) => CaptureStatus::Error,
        }
    }
}

impl Drop for LoopbackCapture {
    fn drop(&mut self) {
        let _ = unsafe {
            self.enumerator
                .UnregisterEndpointNotificationCallback(&self.notification)
        };
        let _ = unsafe { self.audio_client.Stop() };
        if let Some(handle) = self.mmcss_task.take() {
            let _ = unsafe { AvRevertMmThreadCharacteristics(handle) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_waveformat_is_48k_float_extensible() {
        let waveformat = capture_waveformat(2, WAVEFORMAT_MASK_STEREO);
        let format = waveformat.Format;
        assert_eq!({ format.wFormatTag }, WAVE_FORMAT_EXTENSIBLE as u16);
        assert_eq!({ format.nChannels }, 2);
        assert_eq!({ format.nSamplesPerSec }, 48000);
        assert_eq!({ format.wBitsPerSample }, 32);
        assert_eq!({ format.nBlockAlign }, 8);
        assert_eq!({ format.nAvgBytesPerSec }, 48000 * 8);
        assert_eq!({ format.cbSize }, 22);
        assert_eq!({ waveformat.SubFormat }, KSDATAFORMAT_SUBTYPE_IEEE_FLOAT);
        assert_eq!(unsafe { waveformat.Samples.wValidBitsPerSample }, 32);
        assert_eq!({ waveformat.dwChannelMask }, 0x3);
    }

    #[test]
    fn capture_waveformat_scales_block_align_with_channels() {
        let surround71 = capture_waveformat(8, WAVEFORMAT_MASK_SURROUND71);
        let format = surround71.Format;
        assert_eq!({ format.nBlockAlign }, 32);
        assert_eq!({ format.nAvgBytesPerSec }, 48000 * 32);
        let surround51 = capture_waveformat(6, WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS);
        let format = surround51.Format;
        assert_eq!({ format.nBlockAlign }, 24);
    }

    #[test]
    fn speaker_masks_match_windows_values() {
        assert_eq!(WAVEFORMAT_MASK_STEREO, 0x3);
        assert_eq!(WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS, 0x3F);
        assert_eq!(WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS, 0x60F);
        assert_eq!(WAVEFORMAT_MASK_SURROUND71, 0x63F);
    }

    #[test]
    fn capture_formats_cover_stereo_and_surround() {
        assert_eq!(CAPTURE_FORMATS[0].channel_count, 2);
        assert_eq!(CAPTURE_FORMATS[0].name, "Stereo");
        assert_eq!(CAPTURE_FORMATS[1].channel_count, 6);
        assert_eq!(CAPTURE_FORMATS[1].name, "Surround 5.1");
        assert_eq!(CAPTURE_FORMATS[1].channel_mask, 0x3F);
        assert_eq!(CAPTURE_FORMATS[2].channel_count, 8);
        assert_eq!(CAPTURE_FORMATS[2].name, "Surround 7.1");
        assert_eq!(CAPTURE_FORMATS[2].channel_mask, 0x63F);
    }

    #[test]
    fn pretty_string_names_layouts() {
        let stereo = capture_waveformat(2, WAVEFORMAT_MASK_STEREO);
        assert_eq!(waveformat_to_pretty_string(&stereo), "F32 48000 2.0");
        let surround51 = capture_waveformat(6, WAVEFORMAT_MASK_SURROUND51_WITH_BACKSPEAKERS);
        assert_eq!(waveformat_to_pretty_string(&surround51), "F32 48000 5.1");
        let sides = capture_waveformat(6, WAVEFORMAT_MASK_SURROUND51_WITH_SIDESPEAKERS);
        assert_eq!(
            waveformat_to_pretty_string(&sides),
            "F32 48000 5.1 (sidespeakers)"
        );
        let surround71 = capture_waveformat(8, WAVEFORMAT_MASK_SURROUND71);
        assert_eq!(waveformat_to_pretty_string(&surround71), "F32 48000 7.1");
        let unknown = capture_waveformat(4, 0x33);
        assert_eq!(
            waveformat_to_pretty_string(&unknown),
            "F32 48000 4 channels (unrecognized)"
        );
    }

    #[test]
    fn pretty_string_flags_non_float_subformats() {
        let mut waveformat = capture_waveformat(2, WAVEFORMAT_MASK_STEREO);
        waveformat.SubFormat = windows::core::GUID::zeroed();
        assert!(waveformat_to_pretty_string(&waveformat).starts_with("UNKNOWN"));
    }

    #[test]
    #[ignore = "plays a short system sound on the default render device"]
    fn loopback_hears_a_system_sound() {
        let mut capture =
            LoopbackCapture::open(240, 2, false, None, None).expect("default render capture");
        let player = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                r"(New-Object Media.SoundPlayer 'C:\Windows\Media\Alarm01.wav').PlaySync()",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("powershell must start");
        let started = std::time::Instant::now();
        let mut peak = 0.0f32;
        let mut frames = 0usize;
        let mut buffer = vec![0.0f32; 480];
        while started.elapsed() < std::time::Duration::from_millis(2500) {
            if capture.sample(&mut buffer) == CaptureStatus::Ok {
                frames += 1;
                peak = buffer
                    .iter()
                    .fold(peak, |peak, sample| peak.max(sample.abs()));
            }
        }
        let mut player = player;
        let _ = player.kill();
        eprintln!("captured {frames} frames of 5 ms, peak amplitude {peak}");
        assert!(frames > 50);
        assert!(
            peak > 0.0001,
            "no audible samples were captured, peak {peak}"
        );
    }

    #[test]
    fn default_render_device_opens_for_every_supported_channel_count() {
        for channels in [2usize, 6, 8] {
            let capture = LoopbackCapture::open(240, channels, true, None, None)
                .unwrap_or_else(|error| panic!("{channels} channel capture failed: {error}"));
            assert!(capture.default_latency_ms() > 0);
        }
    }

    #[test]
    fn silent_flag_is_bit_one() {
        assert_eq!(SILENT_FLAG, 2);
    }
}
