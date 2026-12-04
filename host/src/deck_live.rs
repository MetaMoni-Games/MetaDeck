use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Instant;

use meta_deck_proto::input::handler::PACKETS_PER_TURN;
use meta_deck_proto::{InputConfig, InputEvent, InputHandler, InputStore, StreamTouchPort};
use meta_deck_video::{
    ClientConfig, DEFAULT_QUEUE_CAPACITY, EncoderCapabilities, VideoContext, VideoPacket,
    VideoPipeline, VideoSettings,
};
use tokio::sync::mpsc::error::TrySendError;

use crate::deck_session::{Encodable, InputSink, LiveStream, SourceFrame};
use crate::deck_wire::{Refusal, StreamCodec, StreamConfig};
use crate::video_bridge::{POLL_INTERVAL, touch_port};

const INPUT_SESSION_ID: &str = "metadeck";
const VIDEO_FORMAT_H264: i32 = 0;
const VIDEO_FORMAT_HEVC: i32 = 1;
const HEVC_MODE_DISABLED: i32 = 1;
const CODEC_DEFAULT_SLICES_PER_FRAME: i32 = 1;
const CODEC_DEFAULT_REF_FRAMES: i32 = 0;
const CODEC_DEFAULT_CSC_MODE: i32 = 0;
const SDR: i32 = 0;
const YUV420: i32 = 0;
const INTRA_REFRESH_OFF: i32 = 0;
const FRAMERATE_X100_UNSET: i32 = 0;

pub struct LiveParts {
    pub settings: VideoSettings,
    pub capabilities: EncoderCapabilities,
    pub reprobe_requested: Arc<AtomicBool>,
    pub input_store: InputStore,
    pub input_config: InputConfig,
    pub turn: Arc<Turn>,
}

#[derive(Default)]
pub struct Turn {
    holder: Mutex<Option<Arc<AtomicBool>>>,
    freed: Condvar,
}

impl Turn {
    pub fn taken(&self) -> bool {
        self.holder().is_some()
    }

    pub fn settle(&self) {
        let mut holder = self.holder();
        while holder
            .as_ref()
            .is_some_and(|leaving| leaving.load(Ordering::SeqCst))
        {
            holder = self.freed.wait(holder).expect("MetaDeck turn lock");
        }
    }

    fn claim(self: &Arc<Self>) -> Option<(Slot, Arc<AtomicBool>)> {
        let mut holder = self.holder();
        if holder.is_some() {
            return None;
        }
        let leaving = Arc::new(AtomicBool::new(false));
        *holder = Some(Arc::clone(&leaving));
        Some((Slot(Arc::clone(self)), leaving))
    }

    fn holder(&self) -> MutexGuard<'_, Option<Arc<AtomicBool>>> {
        self.holder.lock().expect("MetaDeck turn lock")
    }
}

pub fn encodable(capabilities: Option<&EncoderCapabilities>) -> Encodable {
    Encodable {
        h264: capabilities.is_some(),
        hevc: capabilities.is_some_and(|found| found.active_hevc_mode != HEVC_MODE_DISABLED),
    }
}

pub fn client_config(config: &StreamConfig, bitrate_kbps: u32) -> Option<ClientConfig> {
    Some(ClientConfig {
        width: i32::try_from(config.width).ok()?,
        height: i32::try_from(config.height).ok()?,
        framerate: i32::try_from(config.framerate).ok()?,
        framerate_x100: FRAMERATE_X100_UNSET,
        bitrate: i32::try_from(bitrate_kbps).ok()?,
        slices_per_frame: CODEC_DEFAULT_SLICES_PER_FRAME,
        num_ref_frames: CODEC_DEFAULT_REF_FRAMES,
        encoder_csc_mode: CODEC_DEFAULT_CSC_MODE,
        video_format: match config.codec {
            StreamCodec::H264 => VIDEO_FORMAT_H264,
            StreamCodec::Hevc => VIDEO_FORMAT_HEVC,
        },
        dynamic_range: SDR,
        chroma_sampling_type: YUV420,
        enable_intra_refresh: INTRA_REFRESH_OFF,
    })
}

pub fn start(
    parts: LiveParts,
    config: &StreamConfig,
    bitrate_kbps: u32,
) -> Result<LiveStream, Refusal> {
    let client = client_config(config, bitrate_kbps).ok_or(Refusal::CannotServe)?;
    let (slot, leaving) = parts.turn.claim().ok_or(Refusal::Busy)?;

    let video = VideoContext::new();
    let events = video.clone();
    let input = spawn_input(parts.input_store, parts.input_config, move |event| {
        apply_event(&events, event);
    })
    .map_err(|error| {
        tracing::error!("Failed to start the MetaDeck input thread: {error}");
        Refusal::CannotServe
    })?;

    let (frame_sender, frames) = tokio::sync::mpsc::channel(DEFAULT_QUEUE_CAPACITY);
    let pump = Pump {
        slot,
        video: video.clone(),
        pipeline: VideoPipeline::new(parts.settings, parts.capabilities),
        client,
        reprobe_requested: parts.reprobe_requested,
        frames: frame_sender,
        input: input.clone(),
    };
    thread::Builder::new()
        .name(String::from("deck::video"))
        .spawn(move || pump.run())
        .map_err(|error| {
            tracing::error!("Failed to start the MetaDeck video thread: {error}");
            Refusal::CannotServe
        })?;

    Ok(LiveStream {
        frames,
        request_keyframe: Box::new(move || video.idr.raise(true)),
        input: Box::new(LiveInput { input, leaving }),
        epoch: Instant::now(),
    })
}

struct Slot(Arc<Turn>);

impl Drop for Slot {
    fn drop(&mut self) {
        *self.0.holder() = None;
        self.0.freed.notify_all();
    }
}

fn apply_event(video: &VideoContext, event: InputEvent) {
    match event {
        InputEvent::ToggleCursor => {
            let shown = video.display_cursor.load(Ordering::SeqCst);
            video.display_cursor.store(!shown, Ordering::SeqCst);
        }
        InputEvent::SwitchDisplay(index) => {
            if let Ok(index) = i32::try_from(index) {
                video.switch_display.raise(index);
            }
        }
    }
}

fn source_frame(packet: VideoPacket) -> SourceFrame {
    SourceFrame {
        index: packet.frame.frame_index,
        keyframe: packet.frame.idr,
        captured: packet.frame_timestamp,
        data: packet.frame.data,
    }
}

struct Pump {
    slot: Slot,
    video: VideoContext,
    pipeline: VideoPipeline,
    client: ClientConfig,
    reprobe_requested: Arc<AtomicBool>,
    frames: tokio::sync::mpsc::Sender<SourceFrame>,
    input: Sender<InputCommand>,
}

impl Pump {
    fn run(self) {
        let Pump {
            slot,
            video,
            pipeline,
            client,
            reprobe_requested,
            frames,
            input,
        } = self;
        let pipeline_context = video.clone();
        let spawned = thread::Builder::new()
            .name(String::from("deck::pipeline"))
            .spawn(move || {
                if let Err(error) = pipeline.run(client, &pipeline_context) {
                    tracing::error!("MetaDeck video pipeline ended with an error: {error}");
                    reprobe_requested.store(true, Ordering::SeqCst);
                }
            });
        let handle = match spawned {
            Ok(handle) => handle,
            Err(error) => {
                tracing::error!("Failed to start the MetaDeck pipeline thread: {error}");
                return;
            }
        };

        loop {
            if let Some(port) = video.touch_port.try_pop() {
                let _ = input.send(InputCommand::TouchPort(touch_port(&port)));
            }
            let _ = video.hdr.try_pop();
            match video.packets.pop_timeout(POLL_INTERVAL) {
                Some(packet) => match frames.try_send(source_frame(packet)) {
                    Ok(()) | Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Closed(_)) => break,
                },
                None => {
                    if frames.is_closed() || handle.is_finished() {
                        break;
                    }
                }
            }
        }

        video.shutdown.raise(true);
        video.packets.stop();
        if handle.join().is_err() {
            tracing::error!("MetaDeck video pipeline thread panicked");
        }
        drop(slot);
    }
}

enum InputCommand {
    Packet(Vec<u8>),
    TouchPort(StreamTouchPort),
    ReleaseAll(Sender<()>),
}

struct LiveInput {
    input: Sender<InputCommand>,
    leaving: Arc<AtomicBool>,
}

impl InputSink for LiveInput {
    fn packet(&mut self, packet: Vec<u8>) {
        let _ = self.input.send(InputCommand::Packet(packet));
    }

    fn release_all(&mut self) {
        let (released, done) = mpsc::channel();
        if self.input.send(InputCommand::ReleaseAll(released)).is_ok() {
            let _ = done.recv();
        }
    }
}

impl Drop for LiveInput {
    fn drop(&mut self) {
        self.leaving.store(true, Ordering::SeqCst);
    }
}

fn spawn_input(
    store: InputStore,
    config: InputConfig,
    on_event: impl FnMut(InputEvent) + Send + 'static,
) -> io::Result<Sender<InputCommand>> {
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name(String::from("deck::input"))
        .spawn(move || input_thread(&store, config, &receiver, on_event))?;
    Ok(sender)
}

fn input_thread(
    store: &InputStore,
    config: InputConfig,
    receiver: &Receiver<InputCommand>,
    mut on_event: impl FnMut(InputEvent),
) {
    let (feedback, _unread_feedback) = mpsc::channel();
    let mut handler = store.alloc(INPUT_SESSION_ID, config, feedback);

    loop {
        let command = match handler.next_deadline() {
            Some(deadline) => {
                let wait = deadline.saturating_duration_since(Instant::now());
                match receiver.recv_timeout(wait) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match receiver.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            },
        };

        let mut pending = command;
        while let Some(command) = pending.take() {
            match command {
                InputCommand::Packet(packet) => {
                    let _ = handler.queue_packet(packet);
                }
                InputCommand::TouchPort(port) => handler.set_touch_port(port),
                InputCommand::ReleaseAll(released) => {
                    drain(&mut handler);
                    handler.reset();
                    let _ = released.send(());
                }
            }
            pending = receiver.try_recv().ok();
        }

        drain(&mut handler);
        handler.tick(Instant::now());
        for event in handler.take_events() {
            on_event(event);
        }
    }

    drain(&mut handler);
    handler.reset();
    tracing::debug!("MetaDeck input thread ended");
}

fn drain(handler: &mut InputHandler) {
    while handler.process_queued(Instant::now()) == PACKETS_PER_TURN {}
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use meta_deck_platform::{
        FeedbackSender, GamepadArrival, GamepadBattery, GamepadId, GamepadMotion, GamepadState,
        GamepadTouch, InputPlatform, PenInput, PlatformCaps, TouchInput, TouchPort,
    };

    use super::*;
    use crate::deck_input::{PointerSpace, input_packet};
    use crate::deck_wire::{Button, ClientMessage};

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl Recorder {
        fn note(&self, line: String) {
            self.0.lock().expect("test mutex").push(line);
        }

        fn lines(&self) -> Vec<String> {
            self.0.lock().expect("test mutex").clone()
        }
    }

    impl InputPlatform for Recorder {
        fn mouse_location(&mut self) -> Option<(i32, i32)> {
            None
        }

        fn move_mouse(&mut self, _delta_x: i32, _delta_y: i32) {}

        fn move_mouse_in_port(&mut self, _touch_port: &TouchPort, _delta_x: i32, _delta_y: i32) {}

        fn abs_mouse(&mut self, _touch_port: &TouchPort, _x: f32, _y: f32) {}

        fn button_mouse(&mut self, button: i32, release: bool) {
            self.note(format!("button {button} release {release}"));
        }

        fn scroll(&mut self, distance: i32) {
            self.note(format!("scroll {distance}"));
        }

        fn hscroll(&mut self, _distance: i32) {}

        fn keyboard_update(&mut self, modcode: u16, release: bool, _flags: u8, _extended: bool) {
            self.note(format!("key {modcode:#x} release {release}"));
        }

        fn unicode(&mut self, utf8: &[u8]) {
            self.note(format!("text {}", String::from_utf8_lossy(utf8)));
        }

        fn touch_update(&mut self, _touch_port: &TouchPort, _touch: &TouchInput) {}

        fn pen_update(&mut self, _touch_port: &TouchPort, _pen: &PenInput) {}

        fn alloc_gamepad(
            &mut self,
            _id: GamepadId,
            _arrival: &GamepadArrival,
            _feedback: FeedbackSender,
        ) -> Result<(), String> {
            Err(String::from("no gamepads in this test"))
        }

        fn rebind_gamepad(
            &mut self,
            _id: GamepadId,
            _feedback: FeedbackSender,
        ) -> Result<(), String> {
            Err(String::from("no gamepads in this test"))
        }

        fn free_gamepad(&mut self, _global_index: i32) {}

        fn gamepad_update(&mut self, _global_index: i32, _state: &GamepadState) {}

        fn gamepad_touch(&mut self, _touch: &GamepadTouch) {}

        fn gamepad_motion(&mut self, _motion: &GamepadMotion) {}

        fn gamepad_battery(&mut self, _battery: &GamepadBattery) {}

        fn capabilities(&self) -> PlatformCaps {
            PlatformCaps::default()
        }
    }

    fn store(recorder: &Recorder) -> InputStore {
        let platform = recorder.clone();
        InputStore::new(Box::new(move || Box::new(platform)))
    }

    fn packet(message: ClientMessage) -> Vec<u8> {
        let space = PointerSpace::new(1920, 1080).expect("1920x1080 fits");
        input_packet(&message, space).expect("an input message")
    }

    fn wait_for(recorder: &Recorder, done: impl Fn(&[String]) -> bool) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let lines = recorder.lines();
            if done(&lines) {
                return lines;
            }
            assert!(
                Instant::now() < deadline,
                "the input thread reacted: {lines:?}"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn stream_parameters_the_client_does_not_send_are_the_codec_defaults() {
        let config = StreamConfig {
            codec: StreamCodec::Hevc,
            width: 1920,
            height: 1080,
            framerate: 60,
        };
        let client = client_config(&config, 20000).expect("the values fit");
        let codec =
            meta_deck_nvenc::VideoConfig::new(1920, 1080, 60, 20000, meta_deck_nvenc::Codec::Hevc);
        assert_eq!(client.width, 1920);
        assert_eq!(client.height, 1080);
        assert_eq!(client.framerate, 60);
        assert_eq!(client.bitrate, 20000);
        assert_eq!(client.video_format, 1);
        assert_eq!(client.framerate_x100 as u32, codec.framerate_x100);
        assert_eq!(client.slices_per_frame as u32, codec.slices_per_frame);
        assert_eq!(client.num_ref_frames as u32, codec.num_ref_frames);
        assert_eq!(client.encoder_csc_mode as u32, codec.encoder_csc_mode);
        assert_eq!(
            meta_deck_nvenc::DynamicRange::from_raw(client.dynamic_range),
            codec.dynamic_range
        );
        assert_eq!(
            meta_deck_nvenc::ChromaSampling::from_raw(client.chroma_sampling_type),
            codec.chroma_sampling
        );
        assert_eq!(client.enable_intra_refresh != 0, codec.intra_refresh);

        let h264 = StreamConfig {
            codec: StreamCodec::H264,
            ..config
        };
        assert_eq!(
            client_config(&h264, 20000).map(|client| client.video_format),
            Some(0)
        );
        assert!(client_config(&config, u32::MAX).is_none());
    }

    #[test]
    fn nothing_is_encodable_without_a_probed_encoder() {
        assert_eq!(
            encodable(None),
            Encodable {
                h264: false,
                hevc: false
            }
        );
    }

    #[test]
    fn input_reaches_the_platform_and_is_released_when_the_session_goes() {
        let recorder = Recorder::default();
        let input = spawn_input(store(&recorder), InputConfig::default(), |_| {})
            .expect("the input thread starts");
        let mut sink = LiveInput {
            input,
            leaving: Arc::default(),
        };
        sink.packet(packet(ClientMessage::Button {
            button: Button::Left,
            pressed: true,
        }));
        sink.packet(packet(ClientMessage::Text('\u{d55c}')));
        let lines = wait_for(&recorder, |lines| lines.len() >= 2);
        assert_eq!(lines[0], "button 1 release false");
        assert_eq!(lines[1], "text \u{d55c}");

        drop(sink);
        let lines = wait_for(&recorder, |lines| lines.len() >= 3);
        assert_eq!(lines[2], "button 1 release true");
    }

    #[test]
    fn release_all_lets_go_while_the_thread_keeps_running() {
        let recorder = Recorder::default();
        let input = spawn_input(store(&recorder), InputConfig::default(), |_| {})
            .expect("the input thread starts");
        let mut sink = LiveInput {
            input,
            leaving: Arc::default(),
        };
        sink.packet(packet(ClientMessage::Button {
            button: Button::Right,
            pressed: true,
        }));
        sink.release_all();
        let lines = recorder.lines();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "button 3 release false");
        assert_eq!(lines[1], "button 3 release true");
        sink.packet(packet(ClientMessage::Wheel(-120)));
        let lines = wait_for(&recorder, |lines| lines.len() >= 3);
        assert_eq!(lines[2], "scroll -120");
    }

    #[test]
    fn the_turn_is_one_at_a_time_and_free_again_when_the_slot_is_dropped() {
        let turn = Arc::new(Turn::default());
        assert!(!turn.taken());
        let (slot, leaving) = turn.claim().expect("a free turn");
        assert!(turn.taken());
        assert!(turn.claim().is_none());
        turn.settle();
        assert!(turn.claim().is_none());

        leaving.store(true, Ordering::SeqCst);
        let (about_to_free, freeing) = mpsc::channel::<()>();
        let freer = thread::spawn(move || {
            let _ = freeing.recv();
            drop(slot);
        });
        drop(about_to_free);
        turn.settle();
        assert!(!turn.taken());
        freer.join().expect("the freeing thread");
        assert!(turn.claim().is_some());
    }
}
