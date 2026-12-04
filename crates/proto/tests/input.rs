use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use meta_deck_platform::buttons::{BACK, HOME, START};
use meta_deck_platform::{
    Feedback, FeedbackSender, GamepadArrival, GamepadBattery, GamepadId, GamepadMotion,
    GamepadState, GamepadTouch, InputPlatform, PenInput, PlatformCaps, TouchInput, TouchPort,
};
use meta_deck_proto::input::handler::PACKETS_PER_TURN;
use meta_deck_proto::input::packet::{
    KEY_DOWN_EVENT_MAGIC, KEY_UP_EVENT_MAGIC, LI_ROT_UNKNOWN, LI_TOUCH_EVENT_CANCEL_ALL,
    LI_TOUCH_EVENT_DOWN, LI_TOUCH_EVENT_MOVE, MODIFIER_ALT, MODIFIER_CTRL, MODIFIER_EXTENDED,
    MODIFIER_SHIFT, MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5, MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5,
    MOUSE_MOVE_ABS_MAGIC, MOUSE_MOVE_REL_MAGIC_GEN5, MULTI_CONTROLLER_MAGIC_GEN5,
    SCROLL_MAGIC_GEN5, SS_CONTROLLER_ARRIVAL_MAGIC, SS_CONTROLLER_BATTERY_MAGIC,
    SS_CONTROLLER_MOTION_MAGIC, SS_CONTROLLER_TOUCH_MAGIC, SS_HSCROLL_MAGIC, SS_PEN_MAGIC,
    SS_TOUCH_MAGIC, UTF8_TEXT_EVENT_MAGIC,
};
use meta_deck_proto::{
    DisplayGeometry, GamepadDriver, InputConfig, InputError, InputEvent, InputHandler,
    StreamTouchPort,
};

#[derive(Debug, Clone, PartialEq)]
enum Call {
    MoveMouse(i32, i32),
    MoveMouseInPort(TouchPort, i32, i32),
    AbsMouse(TouchPort, f32, f32),
    ButtonMouse(i32, bool),
    Scroll(i32),
    HScroll(i32),
    Keyboard {
        modcode: u16,
        release: bool,
        flags: u8,
        extended: bool,
    },
    Unicode(Vec<u8>),
    Touch(TouchPort, TouchInput),
    Pen(TouchPort, PenInput),
    AllocGamepad(GamepadId, GamepadArrival),
    RebindGamepad(GamepadId),
    FreeGamepad(i32),
    GamepadUpdate(i32, GamepadState),
    GamepadTouch(GamepadTouch),
    GamepadMotion(GamepadMotion),
    GamepadBattery(GamepadBattery),
}

struct MockPlatform {
    calls: Arc<Mutex<Vec<Call>>>,
    senders: Arc<Mutex<Vec<FeedbackSender>>>,
    fail_alloc: Arc<AtomicBool>,
    fail_rebind: Arc<AtomicBool>,
}

impl MockPlatform {
    fn record(&self, call: Call) {
        self.calls.lock().unwrap().push(call);
    }
}

impl InputPlatform for MockPlatform {
    fn mouse_location(&mut self) -> Option<(i32, i32)> {
        None
    }

    fn move_mouse(&mut self, delta_x: i32, delta_y: i32) {
        self.record(Call::MoveMouse(delta_x, delta_y));
    }

    fn move_mouse_in_port(&mut self, touch_port: &TouchPort, delta_x: i32, delta_y: i32) {
        self.record(Call::MoveMouseInPort(*touch_port, delta_x, delta_y));
    }

    fn abs_mouse(&mut self, touch_port: &TouchPort, x: f32, y: f32) {
        self.record(Call::AbsMouse(*touch_port, x, y));
    }

    fn button_mouse(&mut self, button: i32, release: bool) {
        self.record(Call::ButtonMouse(button, release));
    }

    fn scroll(&mut self, distance: i32) {
        self.record(Call::Scroll(distance));
    }

    fn hscroll(&mut self, distance: i32) {
        self.record(Call::HScroll(distance));
    }

    fn keyboard_update(&mut self, modcode: u16, release: bool, flags: u8, extended: bool) {
        self.record(Call::Keyboard {
            modcode,
            release,
            flags,
            extended,
        });
    }

    fn unicode(&mut self, utf8: &[u8]) {
        self.record(Call::Unicode(utf8.to_vec()));
    }

    fn touch_update(&mut self, touch_port: &TouchPort, touch: &TouchInput) {
        self.record(Call::Touch(*touch_port, *touch));
    }

    fn pen_update(&mut self, touch_port: &TouchPort, pen: &PenInput) {
        self.record(Call::Pen(*touch_port, *pen));
    }

    fn alloc_gamepad(
        &mut self,
        id: GamepadId,
        arrival: &GamepadArrival,
        feedback: FeedbackSender,
    ) -> Result<(), String> {
        if self.fail_alloc.load(Ordering::SeqCst) {
            return Err("no free virtual device".to_string());
        }
        self.record(Call::AllocGamepad(id, *arrival));
        self.senders.lock().unwrap().push(feedback);
        Ok(())
    }

    fn rebind_gamepad(&mut self, id: GamepadId, feedback: FeedbackSender) -> Result<(), String> {
        if self.fail_rebind.load(Ordering::SeqCst) {
            return Err("gamepad is not attached".to_string());
        }
        self.record(Call::RebindGamepad(id));
        self.senders.lock().unwrap().push(feedback);
        Ok(())
    }

    fn free_gamepad(&mut self, global_index: i32) {
        self.record(Call::FreeGamepad(global_index));
    }

    fn gamepad_update(&mut self, global_index: i32, state: &GamepadState) {
        self.record(Call::GamepadUpdate(global_index, *state));
    }

    fn gamepad_touch(&mut self, touch: &GamepadTouch) {
        self.record(Call::GamepadTouch(*touch));
    }

    fn gamepad_motion(&mut self, motion: &GamepadMotion) {
        self.record(Call::GamepadMotion(*motion));
    }

    fn gamepad_battery(&mut self, battery: &GamepadBattery) {
        self.record(Call::GamepadBattery(*battery));
    }

    fn capabilities(&self) -> PlatformCaps {
        PlatformCaps::default()
    }
}

struct Harness {
    handler: InputHandler,
    calls: Arc<Mutex<Vec<Call>>>,
    senders: Arc<Mutex<Vec<FeedbackSender>>>,
    fail_alloc: Arc<AtomicBool>,
    feedback: Receiver<Feedback>,
    now: Instant,
}

impl Harness {
    fn new() -> Self {
        Self::with_config(InputConfig {
            key_repeat_delay: Duration::ZERO,
            ..InputConfig::default()
        })
    }

    fn with_config(config: InputConfig) -> Self {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let senders = Arc::new(Mutex::new(Vec::new()));
        let fail_alloc = Arc::new(AtomicBool::new(false));
        let (sender, feedback) = mpsc::channel();
        let platform = MockPlatform {
            calls: calls.clone(),
            senders: senders.clone(),
            fail_alloc: fail_alloc.clone(),
            fail_rebind: Arc::new(AtomicBool::new(false)),
        };
        Self {
            handler: InputHandler::new(Box::new(platform), config, sender),
            calls,
            senders,
            fail_alloc,
            feedback,
            now: Instant::now(),
        }
    }

    fn send(&mut self, packet: Vec<u8>) {
        self.handler.handle_packet(&packet, self.now).unwrap();
    }

    fn advance(&mut self, milliseconds: u64) {
        self.now += Duration::from_millis(milliseconds);
        self.handler.tick(self.now);
    }

    fn calls(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }

    fn with_display(mut self) -> Self {
        self.handler.set_touch_port(touch_port());
        self
    }
}

fn touch_port() -> StreamTouchPort {
    StreamTouchPort::from_display(
        &DisplayGeometry {
            width: 3840,
            height: 2160,
            env_width: 3840,
            env_height: 2160,
            ..DisplayGeometry::default()
        },
        1920,
        1080,
    )
}

fn platform_port() -> TouchPort {
    touch_port().platform_port()
}

fn packet(size: usize, magic: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; size];
    bytes[..4].copy_from_slice(&((size - 4) as u32).to_be_bytes());
    bytes[4..8].copy_from_slice(&magic.to_le_bytes());
    bytes
}

fn relative_mouse(delta_x: i16, delta_y: i16) -> Vec<u8> {
    let mut bytes = packet(12, MOUSE_MOVE_REL_MAGIC_GEN5);
    bytes[8..10].copy_from_slice(&delta_x.to_be_bytes());
    bytes[10..12].copy_from_slice(&delta_y.to_be_bytes());
    bytes
}

fn absolute_mouse(x: i16, y: i16, width: i16, height: i16) -> Vec<u8> {
    let mut bytes = packet(18, MOUSE_MOVE_ABS_MAGIC);
    bytes[8..10].copy_from_slice(&x.to_be_bytes());
    bytes[10..12].copy_from_slice(&y.to_be_bytes());
    bytes[14..16].copy_from_slice(&width.to_be_bytes());
    bytes[16..18].copy_from_slice(&height.to_be_bytes());
    bytes
}

fn mouse_button(release: bool, button: u8) -> Vec<u8> {
    let magic = if release {
        MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5
    } else {
        MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5
    };
    let mut bytes = packet(9, magic);
    bytes[8] = button;
    bytes
}

fn scroll(amount: i16) -> Vec<u8> {
    let mut bytes = packet(14, SCROLL_MAGIC_GEN5);
    bytes[8..10].copy_from_slice(&amount.to_be_bytes());
    bytes[10..12].copy_from_slice(&amount.to_be_bytes());
    bytes
}

fn horizontal_scroll(amount: i16) -> Vec<u8> {
    let mut bytes = packet(10, SS_HSCROLL_MAGIC);
    bytes[8..10].copy_from_slice(&amount.to_be_bytes());
    bytes
}

fn keyboard(release: bool, flags: u8, vk: u8, modifiers: u8) -> Vec<u8> {
    let magic = if release {
        KEY_UP_EVENT_MAGIC
    } else {
        KEY_DOWN_EVENT_MAGIC
    };
    let mut bytes = packet(14, magic);
    bytes[8] = flags;
    let key_code = ((0x80u16 << 8) | u16::from(vk)) as i16;
    bytes[9..11].copy_from_slice(&key_code.to_le_bytes());
    bytes[11] = modifiers;
    bytes
}

fn unicode(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&((4 + text.len()) as u32).to_be_bytes());
    bytes.extend_from_slice(&UTF8_TEXT_EVENT_MAGIC.to_le_bytes());
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

struct Pad {
    number: i16,
    mask: i16,
    buttons: u16,
    buttons2: u16,
    left_trigger: u8,
    right_trigger: u8,
    left_stick: (i16, i16),
    right_stick: (i16, i16),
}

impl Pad {
    fn new(number: i16) -> Self {
        Self {
            number,
            mask: 1 << number,
            buttons: 0,
            buttons2: 0,
            left_trigger: 0,
            right_trigger: 0,
            left_stick: (0, 0),
            right_stick: (0, 0),
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = packet(34, MULTI_CONTROLLER_MAGIC_GEN5);
        bytes[8..10].copy_from_slice(&0x001Ai16.to_le_bytes());
        bytes[10..12].copy_from_slice(&self.number.to_le_bytes());
        bytes[12..14].copy_from_slice(&self.mask.to_le_bytes());
        bytes[14..16].copy_from_slice(&0x0014i16.to_le_bytes());
        bytes[16..18].copy_from_slice(&self.buttons.to_le_bytes());
        bytes[18] = self.left_trigger;
        bytes[19] = self.right_trigger;
        bytes[20..22].copy_from_slice(&self.left_stick.0.to_le_bytes());
        bytes[22..24].copy_from_slice(&self.left_stick.1.to_le_bytes());
        bytes[24..26].copy_from_slice(&self.right_stick.0.to_le_bytes());
        bytes[26..28].copy_from_slice(&self.right_stick.1.to_le_bytes());
        bytes[28..30].copy_from_slice(&0x009Ci16.to_le_bytes());
        bytes[30..32].copy_from_slice(&self.buttons2.to_le_bytes());
        bytes[32..34].copy_from_slice(&0x0055i16.to_le_bytes());
        bytes
    }
}

fn arrival(number: u8, kind: u8, capabilities: u16, supported: u32) -> Vec<u8> {
    let mut bytes = packet(16, SS_CONTROLLER_ARRIVAL_MAGIC);
    bytes[8] = number;
    bytes[9] = kind;
    bytes[10..12].copy_from_slice(&capabilities.to_le_bytes());
    bytes[12..16].copy_from_slice(&supported.to_le_bytes());
    bytes
}

fn controller_touch(
    number: u8,
    event_type: u8,
    pointer_id: u32,
    x: f32,
    y: f32,
    pressure: f32,
) -> Vec<u8> {
    let mut bytes = packet(28, SS_CONTROLLER_TOUCH_MAGIC);
    bytes[8] = number;
    bytes[9] = event_type;
    bytes[11] = 1;
    bytes[12..16].copy_from_slice(&pointer_id.to_le_bytes());
    bytes[16..20].copy_from_slice(&x.to_le_bytes());
    bytes[20..24].copy_from_slice(&y.to_le_bytes());
    bytes[24..28].copy_from_slice(&pressure.to_le_bytes());
    bytes
}

fn controller_motion(number: u8, motion_type: u8, x: f32, y: f32, z: f32) -> Vec<u8> {
    let mut bytes = packet(24, SS_CONTROLLER_MOTION_MAGIC);
    bytes[8] = number;
    bytes[9] = motion_type;
    bytes[12..16].copy_from_slice(&x.to_le_bytes());
    bytes[16..20].copy_from_slice(&y.to_le_bytes());
    bytes[20..24].copy_from_slice(&z.to_le_bytes());
    bytes
}

fn controller_battery(number: u8, state: u8, percentage: u8) -> Vec<u8> {
    let mut bytes = packet(12, SS_CONTROLLER_BATTERY_MAGIC);
    bytes[8] = number;
    bytes[9] = state;
    bytes[10] = percentage;
    bytes
}

#[allow(clippy::too_many_arguments)]
fn touch(
    event_type: u8,
    rotation: u16,
    pointer_id: u32,
    x: f32,
    y: f32,
    pressure: f32,
    major: f32,
    minor: f32,
) -> Vec<u8> {
    let mut bytes = packet(36, SS_TOUCH_MAGIC);
    bytes[8] = event_type;
    bytes[10..12].copy_from_slice(&rotation.to_le_bytes());
    bytes[12..16].copy_from_slice(&pointer_id.to_le_bytes());
    bytes[16..20].copy_from_slice(&x.to_le_bytes());
    bytes[20..24].copy_from_slice(&y.to_le_bytes());
    bytes[24..28].copy_from_slice(&pressure.to_le_bytes());
    bytes[28..32].copy_from_slice(&major.to_le_bytes());
    bytes[32..36].copy_from_slice(&minor.to_le_bytes());
    bytes
}

#[allow(clippy::too_many_arguments)]
fn pen(
    event_type: u8,
    tool_type: u8,
    buttons: u8,
    x: f32,
    y: f32,
    pressure: f32,
    rotation: u16,
    tilt: u8,
) -> Vec<u8> {
    let mut bytes = packet(36, SS_PEN_MAGIC);
    bytes[8] = event_type;
    bytes[9] = tool_type;
    bytes[10] = buttons;
    bytes[12..16].copy_from_slice(&x.to_le_bytes());
    bytes[16..20].copy_from_slice(&y.to_le_bytes());
    bytes[20..24].copy_from_slice(&pressure.to_le_bytes());
    bytes[24..26].copy_from_slice(&rotation.to_le_bytes());
    bytes[26] = tilt;
    bytes
}

fn key(modcode: u16, release: bool) -> Call {
    Call::Keyboard {
        modcode,
        release,
        flags: 0,
        extended: false,
    }
}

fn pad_state(
    buttons: u32,
    triggers: (u8, u8),
    left_stick: (i16, i16),
    right_stick: (i16, i16),
) -> GamepadState {
    GamepadState {
        button_flags: buttons,
        lt: triggers.0,
        rt: triggers.1,
        ls_x: left_stick.0,
        ls_y: left_stick.1,
        rs_x: right_stick.0,
        rs_y: right_stick.1,
    }
}

#[test]
fn relative_mouse_without_a_touch_port_moves_the_cursor() {
    let mut harness = Harness::new();
    harness.send(relative_mouse(-5, 300));
    assert_eq!(harness.calls(), vec![Call::MoveMouse(-5, 300)]);
}

#[test]
fn relative_mouse_with_a_touch_port_uses_the_port() {
    let mut harness = Harness::new().with_display();
    harness.send(relative_mouse(7, -9));
    assert_eq!(
        harness.calls(),
        vec![Call::MoveMouseInPort(platform_port(), 7, -9)]
    );
}

#[test]
fn absolute_mouse_is_scaled_through_the_touch_port() {
    let mut harness = Harness::new();
    harness.send(absolute_mouse(960, 540, 1920, 1080));
    assert!(harness.calls().is_empty());

    let mut harness = Harness::new().with_display();
    harness.send(absolute_mouse(960, 540, 1920, 1080));
    assert_eq!(
        harness.calls(),
        vec![Call::AbsMouse(platform_port(), 1920.0, 1080.0)]
    );

    harness.send(absolute_mouse(100, 100, 0, 1080));
    harness.send(absolute_mouse(100, 100, 1920, 0));
    assert!(harness.calls().is_empty());

    harness.send(absolute_mouse(5000, -5, 1920, 1080));
    assert_eq!(
        harness.calls(),
        vec![Call::AbsMouse(platform_port(), 3840.0, 0.0)]
    );
}

#[test]
fn mouse_buttons_ignore_duplicates() {
    let mut harness = Harness::new();
    harness.send(relative_mouse(0, 0));
    harness.calls();

    harness.send(mouse_button(false, 3));
    harness.send(mouse_button(false, 3));
    harness.send(mouse_button(true, 3));
    harness.send(mouse_button(true, 3));
    assert_eq!(
        harness.calls(),
        vec![Call::ButtonMouse(3, false), Call::ButtonMouse(3, true)]
    );

    harness.send(mouse_button(false, 5));
    harness.send(mouse_button(false, 5));
    assert_eq!(
        harness.calls(),
        vec![Call::ButtonMouse(5, false), Call::ButtonMouse(5, false)]
    );
}

#[test]
fn left_release_after_absolute_input_is_delayed_by_ten_milliseconds() {
    let mut harness = Harness::new().with_display();
    harness.send(absolute_mouse(10, 10, 1920, 1080));
    harness.calls();

    harness.send(mouse_button(false, 1));
    harness.send(mouse_button(true, 1));
    assert_eq!(harness.calls(), vec![Call::ButtonMouse(1, false)]);
    assert!(harness.handler.next_deadline().is_some());

    harness.advance(9);
    assert!(harness.calls().is_empty());
    harness.advance(1);
    assert_eq!(harness.calls(), vec![Call::ButtonMouse(1, true)]);
    assert_eq!(harness.handler.next_deadline(), None);
}

#[test]
fn right_click_during_a_pending_left_release_is_a_click_pair() {
    let mut harness = Harness::new().with_display();
    harness.send(absolute_mouse(10, 10, 1920, 1080));
    harness.calls();

    harness.send(mouse_button(false, 1));
    harness.send(mouse_button(true, 1));
    harness.send(mouse_button(false, 3));
    assert_eq!(
        harness.calls(),
        vec![
            Call::ButtonMouse(1, false),
            Call::ButtonMouse(3, false),
            Call::ButtonMouse(3, true),
        ]
    );

    harness.advance(10);
    assert_eq!(harness.calls(), vec![Call::ButtonMouse(1, true)]);
}

#[test]
fn pressing_left_again_cancels_the_delayed_release() {
    let mut harness = Harness::new().with_display();
    harness.send(absolute_mouse(10, 10, 1920, 1080));
    harness.calls();

    harness.send(mouse_button(false, 1));
    harness.send(mouse_button(true, 1));
    harness.send(mouse_button(false, 1));
    assert_eq!(
        harness.calls(),
        vec![Call::ButtonMouse(1, false), Call::ButtonMouse(1, false)]
    );
    harness.advance(20);
    assert!(harness.calls().is_empty());
}

#[test]
fn left_release_after_relative_input_is_immediate() {
    let mut harness = Harness::new();
    harness.send(relative_mouse(1, 1));
    harness.calls();

    harness.send(mouse_button(false, 1));
    harness.send(mouse_button(true, 1));
    assert_eq!(
        harness.calls(),
        vec![Call::ButtonMouse(1, false), Call::ButtonMouse(1, true)]
    );
}

#[test]
fn high_resolution_scrolling_forwards_the_amount() {
    let mut harness = Harness::new();
    harness.send(scroll(60));
    harness.send(horizontal_scroll(-30));
    assert_eq!(harness.calls(), vec![Call::Scroll(60), Call::HScroll(-30)]);
}

#[test]
fn coarse_scrolling_accumulates_full_wheel_ticks() {
    let mut harness = Harness::with_config(InputConfig {
        high_resolution_scrolling: false,
        ..InputConfig::default()
    });

    harness.send(scroll(60));
    assert!(harness.calls().is_empty());
    harness.send(scroll(60));
    assert_eq!(harness.calls(), vec![Call::Scroll(120)]);

    harness.send(scroll(-200));
    assert_eq!(harness.calls(), vec![Call::Scroll(-120)]);
    harness.send(scroll(-40));
    assert_eq!(harness.calls(), vec![Call::Scroll(-120)]);

    harness.send(horizontal_scroll(119));
    assert!(harness.calls().is_empty());
    harness.send(horizontal_scroll(1));
    assert_eq!(harness.calls(), vec![Call::HScroll(120)]);
}

#[test]
fn keyboard_press_release_and_duplicates() {
    let mut harness = Harness::new();
    harness.send(keyboard(false, 0, 0x41, 0));
    harness.send(keyboard(false, 0, 0x41, 0));
    harness.send(keyboard(true, 0, 0x41, 0));
    harness.send(keyboard(true, 0, 0x41, 0));
    assert_eq!(harness.calls(), vec![key(0x41, false), key(0x41, true)]);
}

#[test]
fn keyboard_flags_distinguish_keys_and_reach_the_platform() {
    let mut harness = Harness::new();
    harness.send(keyboard(false, 0, 0x41, 0));
    harness.send(keyboard(false, 1, 0x41, 0));
    assert_eq!(
        harness.calls(),
        vec![
            key(0x41, false),
            Call::Keyboard {
                modcode: 0x41,
                release: false,
                flags: 1,
                extended: false
            }
        ]
    );
}

#[test]
fn modifier_keys_are_remapped_to_their_left_variants() {
    let mut harness = Harness::new();
    harness.send(keyboard(false, 0, 0x10, MODIFIER_SHIFT));
    harness.send(keyboard(false, 0, 0x11, MODIFIER_SHIFT | MODIFIER_CTRL));
    harness.send(keyboard(false, 0, 0x12, 0));
    assert_eq!(
        harness.calls(),
        vec![key(0xA0, false), key(0xA2, false), key(0xA4, false)]
    );
}

#[test]
fn extended_keys_set_the_extended_flag_for_press_and_release() {
    let mut harness = Harness::new();
    harness.send(keyboard(false, 0, 0x27, MODIFIER_EXTENDED));
    harness.send(keyboard(true, 0, 0x27, 0));
    assert_eq!(
        harness.calls(),
        vec![
            Call::Keyboard {
                modcode: 0x27,
                release: false,
                flags: 0,
                extended: true
            },
            Call::Keyboard {
                modcode: 0x27,
                release: true,
                flags: 0,
                extended: true
            },
        ]
    );
}

#[test]
fn requested_modifiers_are_pressed_around_the_key() {
    let mut harness = Harness::new();
    harness.send(keyboard(
        false,
        0,
        0x41,
        MODIFIER_SHIFT | MODIFIER_CTRL | MODIFIER_ALT,
    ));
    assert_eq!(
        harness.calls(),
        vec![
            key(0x10, false),
            key(0x11, false),
            key(0x12, false),
            key(0x41, false),
            key(0x10, true),
            key(0x11, true),
            key(0x12, true),
        ]
    );
}

#[test]
fn held_modifiers_are_not_pressed_again() {
    let mut harness = Harness::new();
    harness.send(keyboard(false, 0, 0x10, MODIFIER_SHIFT));
    harness.calls();
    harness.send(keyboard(false, 0, 0x41, MODIFIER_SHIFT));
    assert_eq!(harness.calls(), vec![key(0x41, false)]);

    harness.send(keyboard(true, 0, 0x10, 0));
    harness.calls();
    harness.send(keyboard(true, 0, 0x41, 0));
    harness.calls();
    harness.send(keyboard(false, 0, 0x42, MODIFIER_SHIFT));
    assert_eq!(
        harness.calls(),
        vec![key(0x10, false), key(0x42, false), key(0x10, true)]
    );
}

#[test]
fn right_alt_can_act_as_the_windows_key() {
    let mut config = InputConfig {
        key_repeat_delay: Duration::ZERO,
        ..InputConfig::default()
    };
    config.enable_rightalt_to_key_win();
    let mut harness = Harness::with_config(config);

    harness.send(keyboard(false, 0, 0xA5, MODIFIER_ALT));
    assert_eq!(harness.calls(), vec![key(0x5B, false)]);

    harness.send(keyboard(false, 0, 0x41, MODIFIER_ALT));
    assert_eq!(harness.calls(), vec![key(0x41, false)]);
}

#[test]
fn held_keys_repeat_after_the_delay_until_released() {
    let mut harness = Harness::with_config(InputConfig::default());
    harness.send(keyboard(false, 0, 0x41, 0));
    assert_eq!(harness.calls(), vec![key(0x41, false)]);

    harness.advance(499);
    assert!(harness.calls().is_empty());
    harness.advance(1);
    assert_eq!(harness.calls(), vec![key(0x41, false)]);

    harness.advance(39);
    assert!(harness.calls().is_empty());
    harness.advance(2);
    assert_eq!(harness.calls(), vec![key(0x41, false)]);

    harness.send(keyboard(true, 0, 0x41, 0));
    assert_eq!(harness.calls(), vec![key(0x41, true)]);
    harness.advance(100);
    assert!(harness.calls().is_empty());
    assert_eq!(harness.handler.next_deadline(), None);
}

#[test]
fn a_new_key_replaces_the_pending_repeat() {
    let mut harness = Harness::with_config(InputConfig::default());
    harness.send(keyboard(false, 0, 0x41, 0));
    harness.advance(300);
    harness.send(keyboard(false, 0, 0x42, 0));
    harness.calls();

    harness.advance(499);
    assert!(harness.calls().is_empty());
    harness.advance(1);
    assert_eq!(harness.calls(), vec![key(0x42, false)]);
}

#[test]
fn shortcut_combinations_raise_events_instead_of_keys() {
    let mut harness = Harness::new();
    harness.send(keyboard(false, 0, 0x11, MODIFIER_CTRL));
    harness.send(keyboard(false, 0, 0x12, MODIFIER_CTRL | MODIFIER_ALT));
    harness.send(keyboard(
        false,
        0,
        0x10,
        MODIFIER_CTRL | MODIFIER_ALT | MODIFIER_SHIFT,
    ));
    harness.calls();

    harness.send(keyboard(false, 0, 0x71, 0));
    harness.send(keyboard(false, 0, 0x4E, 0));
    harness.send(keyboard(false, 0, 0x7C, 0));
    assert!(harness.calls().is_empty());
    assert_eq!(
        harness.handler.take_events(),
        vec![
            InputEvent::SwitchDisplay(1),
            InputEvent::ToggleCursor,
            InputEvent::SwitchDisplay(12)
        ]
    );
    assert!(harness.handler.take_events().is_empty());

    harness.send(keyboard(false, 0, 0x41, 0));
    assert_eq!(harness.calls(), vec![key(0x41, false)]);
}

#[test]
fn shortcut_needs_all_three_modifiers() {
    let mut harness = Harness::new();
    harness.send(keyboard(false, 0, 0x11, MODIFIER_CTRL));
    harness.send(keyboard(false, 0, 0x12, MODIFIER_CTRL | MODIFIER_ALT));
    harness.calls();
    harness.send(keyboard(false, 0, 0x71, 0));
    assert_eq!(harness.calls(), vec![key(0x71, false)]);
    assert!(harness.handler.take_events().is_empty());
}

#[test]
fn disabled_keyboard_and_mouse_drop_input() {
    let config = InputConfig {
        keyboard: false,
        mouse: false,
        ..InputConfig::default()
    };
    let mut harness = Harness::with_config(config).with_display();

    harness.send(keyboard(false, 0, 0x41, 0));
    harness.send(unicode("hi"));
    harness.send(relative_mouse(1, 1));
    harness.send(absolute_mouse(1, 1, 10, 10));
    harness.send(mouse_button(false, 1));
    harness.send(scroll(120));
    harness.send(horizontal_scroll(120));
    harness.send(touch(LI_TOUCH_EVENT_DOWN, 0, 1, 0.5, 0.5, 1.0, 0.0, 0.0));
    harness.send(pen(LI_TOUCH_EVENT_DOWN, 1, 0, 0.5, 0.5, 1.0, 0, 0));
    assert!(harness.calls().is_empty());
}

#[test]
fn unicode_text_is_forwarded_as_utf8() {
    let mut harness = Harness::new();
    harness.send(unicode("a한😀"));
    assert_eq!(
        harness.calls(),
        vec![Call::Unicode("a한😀".as_bytes().to_vec())]
    );
}

#[test]
fn reset_releases_everything_that_is_held() {
    let mut harness = Harness::new();
    harness.send(relative_mouse(1, 1));
    harness.send(keyboard(false, 0, 0x41, 0));
    harness.send(keyboard(false, 0, 0x10, 0));
    harness.send(mouse_button(false, 1));
    harness.send(mouse_button(false, 4));
    harness.send(Pad::new(0).encode());
    harness.calls();

    harness.handler.reset();
    assert_eq!(
        harness.calls(),
        vec![
            Call::ButtonMouse(1, true),
            Call::ButtonMouse(4, true),
            key(0xA0, true),
            key(0x41, true),
            Call::GamepadUpdate(0, GamepadState::default()),
            Call::GamepadTouch(GamepadTouch {
                id: GamepadId {
                    global_index: 0,
                    client_relative_index: 0
                },
                event_type: LI_TOUCH_EVENT_CANCEL_ALL,
                pointer_id: 0,
                x: 0.0,
                y: 0.0,
                pressure: 0.0
            }),
        ]
    );
    assert_eq!(harness.handler.gamepad_slot(0), Some(0));

    harness.handler.reset();
    assert_eq!(harness.calls().len(), 2);
}

#[test]
fn reset_cancels_pending_timers() {
    let mut harness = Harness::with_config(InputConfig::default()).with_display();
    harness.send(absolute_mouse(1, 1, 10, 10));
    harness.send(mouse_button(false, 1));
    harness.send(mouse_button(true, 1));
    harness.send(keyboard(false, 0, 0x41, 0));
    harness.calls();

    harness.handler.reset();
    harness.calls();
    assert_eq!(harness.handler.next_deadline(), None);
    harness.advance(1000);
    assert!(harness.calls().is_empty());
}

#[test]
fn controller_arrival_allocates_a_virtual_gamepad() {
    let mut harness = Harness::new();
    harness.send(arrival(2, 2, 0x1ff, 0x0000_3fff));
    assert_eq!(
        harness.calls(),
        vec![Call::AllocGamepad(
            GamepadId {
                global_index: 0,
                client_relative_index: 2
            },
            GamepadArrival {
                kind: 2,
                capabilities: 0x1ff,
                supported_buttons: 0x0000_3fff
            }
        )]
    );
    assert_eq!(harness.handler.gamepad_slot(2), Some(0));
    assert_eq!(harness.handler.gamepad_slot(0), None);

    harness.send(arrival(2, 1, 0, 0));
    assert_eq!(
        harness.calls(),
        vec![Call::RebindGamepad(GamepadId {
            global_index: 0,
            client_relative_index: 2
        })]
    );
    assert_eq!(harness.handler.allocated_gamepads(), 1);
}

#[test]
fn feedback_senders_are_wired_to_the_platform() {
    let mut harness = Harness::new();
    harness.send(arrival(0, 1, 0, 0));
    let sender = harness.senders.lock().unwrap()[0].clone();
    sender
        .send(Feedback::Rumble {
            id: 0,
            low_freq: 10,
            high_freq: 20,
        })
        .unwrap();
    assert_eq!(
        harness.feedback.try_recv().unwrap(),
        Feedback::Rumble {
            id: 0,
            low_freq: 10,
            high_freq: 20
        }
    );
}

#[test]
fn multi_controller_packets_allocate_update_and_remove_gamepads() {
    let mut harness = Harness::new();

    let mut pad = Pad::new(1);
    pad.buttons = 0x1010;
    pad.buttons2 = 0x0003;
    pad.left_trigger = 200;
    pad.right_trigger = 100;
    pad.left_stick = (-32768, 32767);
    pad.right_stick = (123, -456);
    harness.send(pad.encode());

    assert_eq!(
        harness.calls(),
        vec![
            Call::AllocGamepad(
                GamepadId {
                    global_index: 0,
                    client_relative_index: 1
                },
                GamepadArrival::default()
            ),
            Call::GamepadUpdate(
                0,
                pad_state(0x0003_1010, (200, 100), (-32768, 32767), (123, -456))
            ),
        ]
    );

    pad.mask = 0;
    harness.send(pad.encode());
    assert_eq!(
        harness.calls(),
        vec![
            Call::GamepadUpdate(0, GamepadState::default()),
            Call::FreeGamepad(0),
        ]
    );
    assert_eq!(harness.handler.gamepad_slot(1), None);

    pad.mask = 0;
    harness.send(pad.encode());
    assert!(harness.calls().is_empty());
}

#[test]
fn global_gamepad_slots_are_reused_lowest_first() {
    let mut harness = Harness::new();
    harness.send(Pad::new(0).encode());
    harness.send(Pad::new(2).encode());
    harness.send(Pad::new(5).encode());
    assert_eq!(harness.handler.gamepad_slot(0), Some(0));
    assert_eq!(harness.handler.gamepad_slot(2), Some(1));
    assert_eq!(harness.handler.gamepad_slot(5), Some(2));
    harness.calls();

    let mut remove = Pad::new(0);
    remove.mask = 0;
    harness.send(remove.encode());
    harness.calls();

    harness.send(Pad::new(7).encode());
    assert_eq!(harness.handler.gamepad_slot(7), Some(0));
}

#[test]
fn failed_allocation_releases_the_global_slot() {
    let mut harness = Harness::new();
    harness.fail_alloc.store(true, Ordering::SeqCst);
    harness.send(Pad::new(0).encode());
    assert!(harness.calls().is_empty());
    assert_eq!(harness.handler.gamepad_slot(0), None);

    harness.fail_alloc.store(false, Ordering::SeqCst);
    harness.send(Pad::new(0).encode());
    assert_eq!(harness.handler.gamepad_slot(0), Some(0));
}

#[test]
fn out_of_range_controller_numbers_are_ignored() {
    let mut harness = Harness::new();
    let mut pad = Pad::new(0);
    pad.number = 16;
    harness.send(pad.encode());
    pad.number = -1;
    harness.send(pad.encode());
    harness.send(arrival(16, 1, 0, 0));
    harness.send(controller_battery(200, 1, 1));
    assert!(harness.calls().is_empty());
    assert_eq!(harness.handler.allocated_gamepads(), 0);
}

#[test]
fn gamepads_can_be_disabled() {
    let mut harness = Harness::with_config(InputConfig {
        gamepad_driver: GamepadDriver::None,
        ..InputConfig::default()
    });
    harness.send(Pad::new(0).encode());
    harness.send(arrival(0, 1, 0, 0));
    assert!(harness.calls().is_empty());

    let mut harness = Harness::with_config(InputConfig {
        controller: false,
        ..InputConfig::default()
    });
    harness.send(Pad::new(0).encode());
    assert!(harness.calls().is_empty());
}

#[test]
fn controller_extras_need_an_allocated_gamepad() {
    let mut harness = Harness::new();
    harness.send(controller_touch(0, LI_TOUCH_EVENT_DOWN, 1, 0.5, 0.5, 1.0));
    harness.send(controller_motion(0, 1, 1.0, 2.0, 3.0));
    harness.send(controller_battery(0, 2, 50));
    assert!(harness.calls().is_empty());

    harness.send(arrival(3, 2, 0, 0));
    harness.calls();

    harness.send(controller_touch(3, LI_TOUCH_EVENT_DOWN, 7, 1.5, -0.5, 0.25));
    harness.send(controller_motion(3, 2, 1.0, -2.0, 3.5));
    harness.send(controller_battery(3, 3, 80));
    let id = GamepadId {
        global_index: 0,
        client_relative_index: 3,
    };
    assert_eq!(
        harness.calls(),
        vec![
            Call::GamepadTouch(GamepadTouch {
                id,
                event_type: LI_TOUCH_EVENT_DOWN,
                pointer_id: 7,
                x: 1.0,
                y: 0.0,
                pressure: 0.25
            }),
            Call::GamepadMotion(GamepadMotion {
                id,
                motion_type: 2,
                x: 1.0,
                y: -2.0,
                z: 3.5
            }),
            Call::GamepadBattery(GamepadBattery {
                id,
                state: 3,
                percentage: 80
            }),
        ]
    );
}

#[test]
fn back_button_hold_emulates_home_when_enabled() {
    let mut harness = Harness::with_config(InputConfig {
        back_button_timeout: Some(Duration::from_millis(300)),
        ..InputConfig::default()
    });

    let mut pad = Pad::new(0);
    pad.buttons = BACK as u16;
    harness.send(pad.encode());
    harness.calls();
    assert!(harness.handler.next_deadline().is_some());

    harness.advance(299);
    assert!(harness.calls().is_empty());
    harness.advance(1);
    assert_eq!(
        harness.calls(),
        vec![
            Call::GamepadUpdate(0, pad_state(0, (0, 0), (0, 0), (0, 0))),
            Call::GamepadUpdate(0, pad_state(HOME, (0, 0), (0, 0), (0, 0))),
        ]
    );
    harness.advance(99);
    assert!(harness.calls().is_empty());
    harness.advance(1);
    assert_eq!(
        harness.calls(),
        vec![Call::GamepadUpdate(0, pad_state(0, (0, 0), (0, 0), (0, 0)))]
    );
    assert_eq!(harness.handler.next_deadline(), None);

    harness.send(pad.encode());
    assert_eq!(
        harness.calls(),
        vec![Call::GamepadUpdate(0, pad_state(0, (0, 0), (0, 0), (0, 0)))]
    );

    pad.buttons = START as u16;
    harness.send(pad.encode());
    harness.calls();
    pad.buttons = START as u16 | BACK as u16;
    harness.send(pad.encode());
    assert_eq!(
        harness.calls(),
        vec![Call::GamepadUpdate(
            0,
            pad_state(START | BACK, (0, 0), (0, 0), (0, 0))
        )]
    );
    assert!(harness.handler.next_deadline().is_some());
}

#[test]
fn releasing_back_before_the_timeout_cancels_home() {
    let mut harness = Harness::with_config(InputConfig {
        back_button_timeout: Some(Duration::from_millis(300)),
        ..InputConfig::default()
    });

    let mut pad = Pad::new(0);
    pad.buttons = BACK as u16;
    harness.send(pad.encode());
    harness.advance(100);
    pad.buttons = 0;
    harness.send(pad.encode());
    harness.calls();
    harness.advance(1000);
    assert!(harness.calls().is_empty());
    assert_eq!(harness.handler.next_deadline(), None);
}

#[test]
fn back_button_does_not_emulate_home_by_default() {
    let mut harness = Harness::new();
    let mut pad = Pad::new(0);
    pad.buttons = BACK as u16;
    harness.send(pad.encode());
    harness.calls();
    assert_eq!(harness.handler.next_deadline(), None);
    harness.advance(5000);
    assert!(harness.calls().is_empty());
}

#[test]
fn terminate_gamepads_frees_every_virtual_device() {
    let mut harness = Harness::new();
    harness.send(Pad::new(0).encode());
    harness.send(Pad::new(1).encode());
    harness.calls();

    harness.handler.terminate_gamepads();
    assert_eq!(
        harness.calls(),
        vec![
            Call::GamepadUpdate(0, GamepadState::default()),
            Call::FreeGamepad(0),
            Call::GamepadUpdate(1, GamepadState::default()),
            Call::FreeGamepad(1),
        ]
    );
    assert_eq!(harness.handler.allocated_gamepads(), 0);
}

#[test]
fn dropping_the_handler_frees_gamepads() {
    let harness = Harness::new();
    let calls = harness.calls.clone();
    let Harness { mut handler, .. } = harness;
    handler
        .handle_packet(&Pad::new(0).encode(), Instant::now())
        .unwrap();
    calls.lock().unwrap().clear();
    drop(handler);
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            Call::GamepadUpdate(0, GamepadState::default()),
            Call::FreeGamepad(0)
        ]
    );
}

#[test]
fn touch_events_are_normalized_to_the_monitor() {
    let mut harness = Harness::new();
    harness.send(touch(LI_TOUCH_EVENT_DOWN, 0, 1, 0.5, 0.5, 1.0, 0.0, 0.0));
    assert!(harness.calls().is_empty());

    let mut harness = Harness::new().with_display();
    harness.send(touch(LI_TOUCH_EVENT_MOVE, 450, 9, 0.5, 0.25, 2.0, 0.0, 0.0));
    let calls = harness.calls();
    assert_eq!(calls.len(), 1);
    let Call::Touch(port, event) = &calls[0] else {
        panic!("expected a touch update, got {calls:?}");
    };
    assert_eq!((port.width, port.height), (3840, 2160));
    assert_eq!(event.event_type, LI_TOUCH_EVENT_MOVE);
    assert_eq!(event.rotation, 90);
    assert_eq!(event.pointer_id, 9);
    assert!((event.x - 0.5).abs() < 1e-4);
    assert!((event.y - 0.25).abs() < 1e-4);
    assert_eq!(event.pressure_or_distance, 1.0);
    assert_eq!(event.contact_area_major, 0.0);
    assert_eq!(event.contact_area_minor, 0.0);

    harness.send(touch(
        LI_TOUCH_EVENT_DOWN,
        LI_ROT_UNKNOWN,
        1,
        0.5,
        0.5,
        0.5,
        0.01,
        0.0,
    ));
    let calls = harness.calls();
    let Call::Touch(_, event) = &calls[0] else {
        panic!("expected a touch update");
    };
    assert_eq!(event.rotation, LI_ROT_UNKNOWN);
    assert!(event.contact_area_major > 0.0);
    assert!(event.contact_area_minor > 0.0);
}

#[test]
fn pen_events_carry_tool_buttons_and_tilt() {
    let mut harness = Harness::new().with_display();
    harness.send(pen(LI_TOUCH_EVENT_DOWN, 2, 3, 0.25, 0.75, 0.5, 45, 30));
    let calls = harness.calls();
    assert_eq!(calls.len(), 1);
    let Call::Pen(port, event) = &calls[0] else {
        panic!("expected a pen update, got {calls:?}");
    };
    assert_eq!((port.width, port.height), (3840, 2160));
    assert_eq!(event.event_type, LI_TOUCH_EVENT_DOWN);
    assert_eq!(event.tool_type, 2);
    assert_eq!(event.pen_buttons, 3);
    assert_eq!(event.tilt, 30);
    assert_eq!(event.rotation, 45);
    assert!((event.x - 0.25).abs() < 1e-4);
    assert!((event.y - 0.75).abs() < 1e-4);
    assert_eq!(event.pressure_or_distance, 0.5);
}

#[test]
fn malformed_packets_are_rejected_and_never_dispatched() {
    let mut harness = Harness::new();

    assert_eq!(
        harness.handler.handle_packet(&[1, 2, 3], harness.now),
        Err(InputError::TooShort(3))
    );

    let mut truncated = relative_mouse(1, 1);
    truncated.truncate(10);
    assert!(matches!(
        harness.handler.handle_packet(&truncated, harness.now),
        Err(InputError::Malformed { .. })
    ));

    let mut wrong_size = relative_mouse(1, 1);
    wrong_size[3] = 12;
    wrong_size.extend_from_slice(&[0; 8]);
    assert!(matches!(
        harness.handler.handle_packet(&wrong_size, harness.now),
        Err(InputError::Malformed { .. })
    ));

    let long_text = unicode(&"x".repeat(33));
    assert!(matches!(
        harness.handler.handle_packet(&long_text, harness.now),
        Err(InputError::Malformed { .. })
    ));

    assert!(harness.calls().is_empty());
    assert_eq!(harness.handler.queued_packets(), 0);
}

#[test]
fn unknown_packet_types_are_ignored() {
    let mut harness = Harness::new();
    harness.send(packet(12, 0x0000_000D));
    harness.send(packet(8, 0x1234_5678));
    assert!(harness.calls().is_empty());
}

#[test]
fn queued_relative_moves_are_batched_into_one_move() {
    let mut harness = Harness::new();
    for delta in 1..=3 {
        harness
            .handler
            .queue_packet(relative_mouse(delta, delta * 10))
            .unwrap();
    }
    assert_eq!(harness.handler.queued_packets(), 3);
    assert_eq!(harness.handler.process_queued(harness.now), 1);
    assert_eq!(harness.calls(), vec![Call::MoveMouse(6, 60)]);
    assert_eq!(harness.handler.queued_packets(), 0);
}

#[test]
fn batching_stops_at_a_packet_of_another_type() {
    let mut harness = Harness::new();
    harness.handler.queue_packet(relative_mouse(1, 1)).unwrap();
    harness
        .handler
        .queue_packet(mouse_button(false, 1))
        .unwrap();
    harness.handler.queue_packet(relative_mouse(2, 2)).unwrap();
    assert_eq!(harness.handler.process_queued(harness.now), 3);
    assert_eq!(
        harness.calls(),
        vec![
            Call::MoveMouse(1, 1),
            Call::ButtonMouse(1, false),
            Call::MoveMouse(2, 2)
        ]
    );
}

#[test]
fn relative_moves_that_would_overflow_are_not_batched() {
    let mut harness = Harness::new();
    harness
        .handler
        .queue_packet(relative_mouse(i16::MAX, 0))
        .unwrap();
    harness.handler.queue_packet(relative_mouse(5, 0)).unwrap();
    assert_eq!(harness.handler.process_queued(harness.now), 2);
    assert_eq!(
        harness.calls(),
        vec![
            Call::MoveMouse(i32::from(i16::MAX), 0),
            Call::MoveMouse(5, 0)
        ]
    );
}

#[test]
fn controller_states_batch_across_other_controllers() {
    let mut harness = Harness::new();
    harness.send(Pad::new(0).encode());
    harness.send(Pad::new(1).encode());
    harness.calls();

    let mut first = Pad::new(0);
    first.mask = 3;
    first.left_stick = (1, 1);
    let mut other = Pad::new(1);
    other.mask = 3;
    other.left_stick = (7, 7);
    let mut last = Pad::new(0);
    last.mask = 3;
    last.left_stick = (3, 3);
    harness.handler.queue_packet(first.encode()).unwrap();
    harness.handler.queue_packet(other.encode()).unwrap();
    harness.handler.queue_packet(last.encode()).unwrap();
    assert_eq!(harness.handler.process_queued(harness.now), 2);
    assert_eq!(
        harness.calls(),
        vec![
            Call::GamepadUpdate(0, pad_state(0, (0, 0), (3, 3), (0, 0))),
            Call::GamepadUpdate(1, pad_state(0, (0, 0), (7, 7), (0, 0))),
        ]
    );
}

#[test]
fn absolute_moves_and_scrolls_are_batched() {
    let mut harness = Harness::new().with_display();
    harness
        .handler
        .queue_packet(absolute_mouse(100, 100, 1920, 1080))
        .unwrap();
    harness
        .handler
        .queue_packet(absolute_mouse(960, 540, 1920, 1080))
        .unwrap();
    harness.handler.queue_packet(scroll(120)).unwrap();
    harness.handler.queue_packet(scroll(-20)).unwrap();
    harness.handler.queue_packet(horizontal_scroll(5)).unwrap();
    harness.handler.queue_packet(horizontal_scroll(6)).unwrap();
    assert_eq!(harness.handler.process_queued(harness.now), 3);
    assert_eq!(
        harness.calls(),
        vec![
            Call::AbsMouse(platform_port(), 1920.0, 1080.0),
            Call::Scroll(100),
            Call::HScroll(11)
        ]
    );
}

#[test]
fn processing_is_limited_to_a_turn_of_packets() {
    let mut harness = Harness::new();
    for index in 0..(PACKETS_PER_TURN + 8) {
        harness
            .handler
            .queue_packet(keyboard(index % 2 == 1, 0, 0x41, 0))
            .unwrap();
    }
    assert_eq!(
        harness.handler.process_queued(harness.now),
        PACKETS_PER_TURN
    );
    assert_eq!(harness.handler.queued_packets(), 8);
    assert_eq!(harness.handler.process_queued(harness.now), 8);
    assert_eq!(harness.calls().len(), PACKETS_PER_TURN + 8);
}

#[test]
fn handle_packet_drains_everything_that_was_queued() {
    let mut harness = Harness::new();
    for index in 0..(PACKETS_PER_TURN * 2) {
        harness
            .handler
            .queue_packet(keyboard(index % 2 == 1, 0, 0x41, 0))
            .unwrap();
    }
    harness.send(mouse_button(false, 5));
    assert_eq!(harness.handler.queued_packets(), 0);
    assert_eq!(harness.calls().len(), PACKETS_PER_TURN * 2 + 1);
}

#[test]
fn connecting_wiggles_the_mouse_after_a_short_delay() {
    let mut harness = Harness::new();
    harness.handler.client_connected(harness.now);
    assert!(harness.handler.next_deadline().is_some());
    harness.advance(99);
    assert!(harness.calls().is_empty());
    harness.advance(1);
    assert_eq!(
        harness.calls(),
        vec![Call::MoveMouse(1, 1), Call::MoveMouse(-1, -1)]
    );
    assert_eq!(harness.handler.next_deadline(), None);
}

#[test]
fn touch_port_updates_apply_to_later_input() {
    let mut harness = Harness::new();
    harness.send(relative_mouse(1, 1));
    assert_eq!(harness.calls(), vec![Call::MoveMouse(1, 1)]);
    assert!(!harness.handler.touch_port().is_initialized());

    harness.handler.set_touch_port(touch_port());
    assert!(harness.handler.touch_port().is_initialized());
    harness.send(relative_mouse(1, 1));
    assert_eq!(
        harness.calls(),
        vec![Call::MoveMouseInPort(platform_port(), 1, 1)]
    );
}
