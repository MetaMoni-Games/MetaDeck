#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TouchPort {
    pub offset_x: i32,
    pub offset_y: i32,
    pub width: i32,
    pub height: i32,
    pub logical_width: i32,
    pub logical_height: i32,
    pub env_offset_x: i32,
    pub env_offset_y: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlatformCaps(pub u32);

impl PlatformCaps {
    pub const PEN_TOUCH: u32 = 0x01;
    pub const CONTROLLER_TOUCH: u32 = 0x02;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GamepadState {
    pub button_flags: u32,
    pub lt: u8,
    pub rt: u8,
    pub ls_x: i16,
    pub ls_y: i16,
    pub rs_x: i16,
    pub rs_y: i16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GamepadId {
    pub global_index: i32,
    pub client_relative_index: u8,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GamepadArrival {
    pub kind: u8,
    pub capabilities: u16,
    pub supported_buttons: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GamepadTouch {
    pub id: GamepadId,
    pub event_type: u8,
    pub pointer_id: u32,
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GamepadMotion {
    pub id: GamepadId,
    pub motion_type: u8,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GamepadBattery {
    pub id: GamepadId,
    pub state: u8,
    pub percentage: u8,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TouchInput {
    pub event_type: u8,
    pub rotation: u16,
    pub pointer_id: u32,
    pub x: f32,
    pub y: f32,
    pub pressure_or_distance: f32,
    pub contact_area_major: f32,
    pub contact_area_minor: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PenInput {
    pub event_type: u8,
    pub tool_type: u8,
    pub pen_buttons: u8,
    pub tilt: u8,
    pub rotation: u16,
    pub x: f32,
    pub y: f32,
    pub pressure_or_distance: f32,
    pub contact_area_major: f32,
    pub contact_area_minor: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feedback {
    Rumble {
        id: u16,
        low_freq: u16,
        high_freq: u16,
    },
    RumbleTriggers {
        id: u16,
        left_trigger: u16,
        right_trigger: u16,
    },
    SetMotionEventState {
        id: u16,
        motion_type: u8,
        report_rate: u16,
    },
    SetRgbLed {
        id: u16,
        r: u8,
        g: u8,
        b: u8,
    },
    SetPlayerLeds {
        id: u16,
        solid: u8,
        flashing: u8,
    },
    SetAdaptiveTriggers {
        id: u16,
        event_flags: u8,
        type_left: u8,
        type_right: u8,
        left: [u8; 10],
        right: [u8; 10],
    },
}

pub type FeedbackSender = std::sync::mpsc::Sender<Feedback>;

pub trait InputPlatform: Send {
    fn mouse_location(&mut self) -> Option<(i32, i32)>;
    fn move_mouse(&mut self, delta_x: i32, delta_y: i32);
    fn move_mouse_in_port(&mut self, touch_port: &TouchPort, delta_x: i32, delta_y: i32);
    fn abs_mouse(&mut self, touch_port: &TouchPort, x: f32, y: f32);
    fn button_mouse(&mut self, button: i32, release: bool);
    fn scroll(&mut self, distance: i32);
    fn hscroll(&mut self, distance: i32);
    fn keyboard_update(&mut self, modcode: u16, release: bool, flags: u8, extended: bool);
    fn unicode(&mut self, utf8: &[u8]);
    fn touch_update(&mut self, touch_port: &TouchPort, touch: &TouchInput);
    fn pen_update(&mut self, touch_port: &TouchPort, pen: &PenInput);
    fn alloc_gamepad(
        &mut self,
        id: GamepadId,
        arrival: &GamepadArrival,
        feedback: FeedbackSender,
    ) -> Result<(), String>;
    fn rebind_gamepad(&mut self, id: GamepadId, feedback: FeedbackSender) -> Result<(), String>;
    fn free_gamepad(&mut self, global_index: i32);
    fn gamepad_update(&mut self, global_index: i32, state: &GamepadState);
    fn gamepad_touch(&mut self, touch: &GamepadTouch);
    fn gamepad_motion(&mut self, motion: &GamepadMotion);
    fn gamepad_battery(&mut self, battery: &GamepadBattery);
    fn capabilities(&self) -> PlatformCaps;
}
