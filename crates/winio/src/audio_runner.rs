use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::audio_config::{self, AudioConfig, OpusStreamConfig};
use crate::audio_context::{AudioContext, AudioContextRef};
use crate::audio_error::AudioError;
use crate::audio_sink::{SinkSettings, select_sink};
use crate::com::ComGuard;
use crate::loopback::{CaptureStatus, DefaultDeviceChanged, LoopbackCapture};
use crate::opus_encoder::OpusMultistreamEncoder;
use crate::sample_queue::{SAMPLE_QUEUE_CAPACITY, SampleQueue};
use crate::stop_signal::StopSignal;
use crate::thread_util::{ThreadPriority, adjust_thread_priority, set_thread_name};

pub const MAX_PACKET_BYTES: usize = 1400;
const REINIT_RETRY_INTERVAL: Duration = Duration::from_secs(5);

struct CaptureParams {
    channels: usize,
    frame_size: usize,
    continuous_audio: bool,
    host_audio: bool,
    sinks: SinkSettings,
}

pub struct AudioRunner {
    stop: Arc<StopSignal>,
    queue: Arc<SampleQueue<Vec<f32>>>,
    running: Arc<AtomicBool>,
    capture_thread: Option<JoinHandle<()>>,
    encode_thread: Option<JoinHandle<()>>,
}

impl AudioRunner {
    pub fn start<F>(
        config: AudioConfig,
        sinks: SinkSettings,
        on_packet: F,
    ) -> Result<Self, AudioError>
    where
        F: FnMut(Vec<u8>) + Send + 'static,
    {
        let (stream, frame) = validate_config(&config)?;
        let encoder = OpusMultistreamEncoder::new(&stream)
            .map_err(|error| AudioError::EncoderInit(error.to_string()))?;

        let stop = Arc::new(StopSignal::new());
        let queue = Arc::new(SampleQueue::new(SAMPLE_QUEUE_CAPACITY));
        let running = Arc::new(AtomicBool::new(true));
        let params = CaptureParams {
            channels: stream.channel_count,
            frame_size: frame,
            continuous_audio: config.flags.continuous_audio,
            host_audio: config.flags.host_audio,
            sinks,
        };

        let (init_sender, init_receiver) = mpsc::sync_channel::<Result<(), AudioError>>(1);
        let capture_thread = {
            let stop = Arc::clone(&stop);
            let queue = Arc::clone(&queue);
            let running = Arc::clone(&running);
            thread::Builder::new()
                .name(String::from("audio::capture"))
                .spawn(move || {
                    run_capture_loop(&params, &queue, &stop, &init_sender);
                    queue.stop();
                    running.store(false, Ordering::SeqCst);
                })
                .map_err(|error| AudioError::Thread(error.to_string()))?
        };

        let init_result = init_receiver.recv().unwrap_or_else(|_| {
            Err(AudioError::Thread(String::from(
                "capture thread ended before initialization",
            )))
        });
        if let Err(error) = init_result {
            let _ = capture_thread.join();
            return Err(error);
        }

        let encode_thread = {
            let thread_stop = Arc::clone(&stop);
            let thread_queue = Arc::clone(&queue);
            thread::Builder::new()
                .name(String::from("audio::encode"))
                .spawn(move || {
                    set_thread_name("audio::encode");
                    adjust_thread_priority(ThreadPriority::High);
                    run_encode_loop(encoder, frame, &thread_queue, &thread_stop, on_packet);
                })
                .map_err(|error| {
                    stop.raise();
                    AudioError::Thread(error.to_string())
                })?
        };

        Ok(Self {
            stop,
            queue,
            running,
            capture_thread: Some(capture_thread),
            encode_thread: Some(encode_thread),
        })
    }

    pub fn start_channel(
        config: AudioConfig,
        sinks: SinkSettings,
    ) -> Result<(Self, Receiver<Vec<u8>>), AudioError> {
        let (sender, receiver): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = mpsc::channel();
        let runner = Self::start(config, sinks, move |packet| {
            let _ = sender.send(packet);
        })?;
        Ok((runner, receiver))
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.raise();
        self.queue.stop();
        for handle in [self.capture_thread.take(), self.encode_thread.take()]
            .into_iter()
            .flatten()
        {
            if handle.join().is_err() {
                tracing::error!("Audio thread panicked");
            }
        }
    }
}

impl Drop for AudioRunner {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn validate_config(config: &AudioConfig) -> Result<(OpusStreamConfig, usize), AudioError> {
    if config.packet_duration_ms <= 0 {
        return Err(AudioError::InvalidConfig(format!(
            "packet duration must be positive, got {} ms",
            config.packet_duration_ms
        )));
    }
    let stream = audio_config::resolve_stream_config(config);
    let frame = audio_config::frame_size(config.packet_duration_ms, stream.sample_rate);
    if frame <= 0 {
        return Err(AudioError::InvalidConfig(format!(
            "packet duration {} ms yields an empty frame",
            config.packet_duration_ms
        )));
    }
    Ok((stream, frame as usize))
}

fn claim_sink(context: &AudioContext, params: &CaptureParams) -> Result<(), AudioError> {
    let Some(mut control) = context.control() else {
        return Err(AudioError::CaptureInit(String::from(
            "audio control is unavailable",
        )));
    };
    let selected = select_sink(
        context.sink(),
        control.configured_sink(),
        params.channels,
        params.host_audio,
    )
    .to_owned();
    if context.claim_default_sink() {
        let restore = context.sink().host != selected;
        context.set_restore_sink(restore);
        if restore && !control.set_sink(&selected) {
            return Err(AudioError::CaptureInit(format!(
                "couldn't switch the default sink to [{selected}]"
            )));
        }
    }
    Ok(())
}

fn open_microphone(
    context: &AudioContextRef,
    params: &CaptureParams,
) -> Result<LoopbackCapture, AudioError> {
    let (device, follows_virtual_sink) = {
        let Some(control) = context.control() else {
            return Err(AudioError::CaptureInit(String::from(
                "audio control is unavailable",
            )));
        };
        (
            control.capture_device()?,
            control.follows_assigned_virtual_sink(),
        )
    };
    let on_default_changed: Option<DefaultDeviceChanged> = follows_virtual_sink.then(|| {
        let shared = context.shared();
        Box::new(move || {
            if let Some(mut control) = shared.control() {
                control.reassert_assigned_sink();
            }
        }) as DefaultDeviceChanged
    });
    LoopbackCapture::open(
        params.frame_size,
        params.channels,
        params.continuous_audio,
        device,
        on_default_changed,
    )
}

fn run_capture_loop(
    params: &CaptureParams,
    queue: &SampleQueue<Vec<f32>>,
    stop: &StopSignal,
    init_sender: &mpsc::SyncSender<Result<(), AudioError>>,
) {
    adjust_thread_priority(ThreadPriority::Critical);

    let _com = ComGuard::new();
    let context = AudioContextRef::acquire(&params.sinks);
    let open = || open_microphone(&context, params);
    let opened = claim_sink(&context, params).and_then(|()| open());
    let mut capture = match opened {
        Ok(capture) => capture,
        Err(error) => {
            tracing::error!("Unable to initialize audio capture. The stream will not have audio.");
            let _ = init_sender.send(Err(error));
            return;
        }
    };
    let _ = init_sender.send(Ok(()));

    let samples_per_frame = params.frame_size * params.channels;
    while !stop.is_raised() {
        let mut buffer = vec![0.0f32; samples_per_frame];
        match capture.sample(&mut buffer) {
            CaptureStatus::Ok => {}
            CaptureStatus::Timeout => continue,
            CaptureStatus::Reinit => {
                tracing::info!("Reinitializing audio capture");
                drop(capture);
                let reopened = loop {
                    match open() {
                        Ok(reopened) => break Some(reopened),
                        Err(_) => {
                            tracing::warn!("Couldn't re-initialize audio input");
                            if stop.wait_timeout(REINIT_RETRY_INTERVAL) {
                                break None;
                            }
                        }
                    }
                };
                match reopened {
                    Some(reopened) => {
                        capture = reopened;
                        continue;
                    }
                    None => return,
                }
            }
            CaptureStatus::Error => return,
        }
        queue.raise(buffer);
    }
}

fn run_encode_loop<F>(
    mut encoder: OpusMultistreamEncoder,
    frame: usize,
    queue: &SampleQueue<Vec<f32>>,
    stop: &StopSignal,
    mut on_packet: F,
) where
    F: FnMut(Vec<u8>),
{
    while let Some(samples) = queue.pop() {
        let mut packet = vec![0u8; MAX_PACKET_BYTES];
        match encoder.encode_float(&samples, frame, &mut packet) {
            Ok(bytes) => {
                packet.truncate(bytes);
                on_packet(packet);
            }
            Err(error) => {
                tracing::error!("Couldn't encode audio: {}", error.message);
                stop.raise();
                queue.stop();
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_config::{AudioFlags, STREAM_CONFIGS};
    use std::time::Instant;

    fn collect_packets(receiver: &Receiver<Vec<u8>>, window: Duration) -> Vec<Vec<u8>> {
        let deadline = Instant::now() + window;
        let mut packets = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match receiver.recv_timeout(remaining) {
                Ok(packet) => packets.push(packet),
                Err(_) => break,
            }
        }
        packets
    }

    fn collect_count(receiver: &Receiver<Vec<u8>>, count: usize, limit: Duration) -> Vec<Vec<u8>> {
        let deadline = Instant::now() + limit;
        let mut packets = Vec::new();
        while packets.len() < count {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(remaining) {
                Ok(packet) => packets.push(packet),
                Err(_) => break,
            }
        }
        packets
    }

    fn stereo_config(packet_duration_ms: i32) -> AudioConfig {
        AudioConfig {
            packet_duration_ms,
            channels: 2,
            mask: 0x3,
            custom_surround_params: None,
            flags: AudioFlags {
                continuous_audio: true,
                host_audio: true,
                ..AudioFlags::default()
            },
        }
    }

    #[test]
    fn non_positive_packet_duration_is_rejected() {
        let error = AudioRunner::start(stereo_config(0), SinkSettings::default(), |_| {})
            .err()
            .expect("must fail");
        assert!(matches!(error, AudioError::InvalidConfig(_)));
        let error = AudioRunner::start(stereo_config(-5), SinkSettings::default(), |_| {})
            .err()
            .expect("must fail");
        assert!(matches!(error, AudioError::InvalidConfig(_)));
    }

    #[test]
    fn validate_resolves_stream_and_frame() {
        let (stream, frame) = validate_config(&stereo_config(5)).expect("valid config");
        assert_eq!(stream, STREAM_CONFIGS[0]);
        assert_eq!(frame, 240);
    }

    #[test]
    fn encode_loop_turns_queued_frames_into_packets_until_stopped() {
        let encoder = OpusMultistreamEncoder::new(&STREAM_CONFIGS[0]).expect("encoder");
        let queue = Arc::new(SampleQueue::new(SAMPLE_QUEUE_CAPACITY));
        let stop = Arc::new(StopSignal::new());
        let (sender, receiver) = mpsc::channel::<Vec<u8>>();
        let worker = {
            let queue = Arc::clone(&queue);
            let stop = Arc::clone(&stop);
            thread::spawn(move || {
                run_encode_loop(encoder, 240, &queue, &stop, move |packet| {
                    let _ = sender.send(packet);
                });
            })
        };
        for _ in 0..10 {
            assert!(queue.raise(vec![0.0f32; 480]));
        }
        let packets = collect_count(&receiver, 10, Duration::from_secs(30));
        queue.stop();
        worker.join().expect("encode thread must not panic");
        assert_eq!(packets.len(), 10);
        assert!(receiver.try_recv().is_err());
        for packet in &packets {
            assert!(!packet.is_empty() && packet.len() <= MAX_PACKET_BYTES);
        }
        assert!(!stop.is_raised());
    }

    #[test]
    fn encode_loop_failure_raises_stop_and_closes_the_queue() {
        let encoder = OpusMultistreamEncoder::new(&STREAM_CONFIGS[0]).expect("encoder");
        let queue = Arc::new(SampleQueue::new(SAMPLE_QUEUE_CAPACITY));
        let stop = Arc::new(StopSignal::new());
        queue.raise(vec![0.0f32; 4]);
        let (sender, receiver) = mpsc::channel::<Vec<u8>>();
        run_encode_loop(encoder, 240, &queue, &stop, move |packet| {
            let _ = sender.send(packet);
        });
        assert!(stop.is_raised());
        assert!(!queue.raise(vec![0.0f32; 480]));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn loopback_capture_of_the_default_render_device_encodes_to_opus() {
        let (runner, receiver) =
            AudioRunner::start_channel(stereo_config(5), SinkSettings::default())
                .expect("default render endpoint capture");
        assert!(runner.is_running());
        let packets = collect_packets(&receiver, Duration::from_millis(1200));
        assert!(runner.is_running());
        runner.stop();
        eprintln!("loopback packets captured in 1.2 s: {}", packets.len());
        assert!(
            packets.len() >= 5,
            "only {} packets in 1.2 s",
            packets.len()
        );
        for packet in &packets {
            assert!(!packet.is_empty());
            assert!(packet.len() <= MAX_PACKET_BYTES);
        }
    }

    fn default_render_device() -> String {
        let _com = ComGuard::new();
        let control =
            crate::audio_sink::AudioControl::new(SinkSettings::default()).expect("audio control");
        control.sink_info().expect("sink info").host
    }

    fn make_default(device_id: &str) {
        if default_render_device() == device_id {
            return;
        }
        let _com = ComGuard::new();
        let mut control =
            crate::audio_sink::AudioControl::new(SinkSettings::default()).expect("control");
        assert!(control.set_sink(device_id));
        drop(control);
        assert_eq!(default_render_device(), device_id);
    }

    #[test]
    #[ignore = "switches the PC's default audio device to Steam Streaming Speakers for a moment; run with --ignored"]
    fn a_stream_without_host_audio_moves_the_default_to_the_virtual_sink_and_back() {
        let steam =
            crate::audio_sink::steam_speakers_device_id().expect("Steam Streaming Speakers");
        let original = default_render_device();
        if original == steam {
            crate::audio_sink::reset_default_audio_device(SinkSettings::default());
        }
        let before = default_render_device();
        assert_ne!(before, steam);

        let mut config = stereo_config(5);
        config.flags.host_audio = false;
        let (runner, receiver) =
            AudioRunner::start_channel(config, SinkSettings::default()).expect("capture");
        assert_eq!(default_render_device(), steam);
        let packets = collect_packets(&receiver, Duration::from_millis(600));
        assert!(packets.len() >= 5, "only {} packets", packets.len());
        runner.stop();

        assert_eq!(default_render_device(), before);
        make_default(&original);
    }

    #[test]
    #[ignore = "makes Steam Streaming Speakers the PC's default audio device for a moment; run with --ignored"]
    fn start_up_reset_moves_the_default_away_from_the_steam_speakers() {
        let steam =
            crate::audio_sink::steam_speakers_device_id().expect("Steam Streaming Speakers");
        let original = default_render_device();
        make_default(&steam);

        crate::audio_sink::reset_default_audio_device(SinkSettings::default());
        let reset_to = default_render_device();
        assert_ne!(reset_to, steam);
        let virtual_endpoints = {
            let _com = ComGuard::new();
            crate::audio_sink::AudioControl::new(SinkSettings::default())
                .expect("control")
                .steam_virtual_endpoints()
        };
        assert!(virtual_endpoints.contains(&steam));
        assert!(!virtual_endpoints.contains(&reset_to));

        make_default(&original);
    }

    #[test]
    fn dropping_the_runner_stops_both_threads() {
        let (runner, receiver) =
            AudioRunner::start_channel(stereo_config(10), SinkSettings::default())
                .expect("default render endpoint capture");
        drop(runner);
        let _ = collect_packets(&receiver, Duration::from_millis(50));
        assert!(receiver.recv_timeout(Duration::from_millis(200)).is_err());
    }
}
