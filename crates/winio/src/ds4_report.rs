use std::collections::BTreeMap;

use meta_deck_platform::buttons;
use meta_deck_platform::{GamepadBattery, GamepadState, GamepadTouch};

use crate::moonlight::{
    LI_BATTERY_PERCENTAGE_UNKNOWN, LI_BATTERY_STATE_CHARGING, LI_BATTERY_STATE_DISCHARGING,
    LI_BATTERY_STATE_FULL, LI_BATTERY_STATE_NOT_CHARGING, LI_BATTERY_STATE_NOT_PRESENT,
    LI_MOTION_TYPE_ACCEL, LI_MOTION_TYPE_GYRO, LI_TOUCH_EVENT_CANCEL, LI_TOUCH_EVENT_CANCEL_ALL,
    LI_TOUCH_EVENT_DOWN, LI_TOUCH_EVENT_MOVE, LI_TOUCH_EVENT_UP,
};

pub const DS4_REPORT_EX_BUFFER_SIZE: usize = 63;
pub const EARTH_G: f32 = 9.80665;
pub const DS4_TOUCHPAD_WIDTH: f32 = 1920.0;
pub const DS4_TOUCHPAD_HEIGHT: f32 = 943.0;
pub const DS4_TIMESTAMP_UNIT_NANOSECONDS: i64 = 5333;
const ACCEL_COUNTS_PER_G: f32 = 8192.0;
const GYRO_COUNTS_PER_DPS: f32 = 16.0;

pub const DS4_BUTTON_THUMB_RIGHT: u16 = 1 << 15;
pub const DS4_BUTTON_THUMB_LEFT: u16 = 1 << 14;
pub const DS4_BUTTON_OPTIONS: u16 = 1 << 13;
pub const DS4_BUTTON_SHARE: u16 = 1 << 12;
pub const DS4_BUTTON_TRIGGER_RIGHT: u16 = 1 << 11;
pub const DS4_BUTTON_TRIGGER_LEFT: u16 = 1 << 10;
pub const DS4_BUTTON_SHOULDER_RIGHT: u16 = 1 << 9;
pub const DS4_BUTTON_SHOULDER_LEFT: u16 = 1 << 8;
pub const DS4_BUTTON_TRIANGLE: u16 = 1 << 7;
pub const DS4_BUTTON_CIRCLE: u16 = 1 << 6;
pub const DS4_BUTTON_CROSS: u16 = 1 << 5;
pub const DS4_BUTTON_SQUARE: u16 = 1 << 4;

pub const DS4_SPECIAL_BUTTON_PS: u8 = 1 << 0;
pub const DS4_SPECIAL_BUTTON_TOUCHPAD: u8 = 1 << 1;

pub const DS4_DPAD_NORTH: u16 = 0x0;
pub const DS4_DPAD_NORTHEAST: u16 = 0x1;
pub const DS4_DPAD_EAST: u16 = 0x2;
pub const DS4_DPAD_SOUTHEAST: u16 = 0x3;
pub const DS4_DPAD_SOUTH: u16 = 0x4;
pub const DS4_DPAD_SOUTHWEST: u16 = 0x5;
pub const DS4_DPAD_WEST: u16 = 0x6;
pub const DS4_DPAD_NORTHWEST: u16 = 0x7;
pub const DS4_DPAD_NONE: u16 = 0x8;

const TOUCH_UP_FLAG: u8 = 0x80;
const BATTERY_USB_CONNECTED: u8 = 0x10;
const BATTERY_LEVEL_MASK: u8 = 0x0F;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ds4Touch {
    pub packet_counter: u8,
    pub is_up_tracking_num1: u8,
    pub touch_data1: [u8; 3],
    pub is_up_tracking_num2: u8,
    pub touch_data2: [u8; 3],
}

pub const DS4_TOUCH_UNUSED: Ds4Touch = Ds4Touch {
    packet_counter: 0,
    is_up_tracking_num1: TOUCH_UP_FLAG,
    touch_data1: [0, 0, 0],
    is_up_tracking_num2: TOUCH_UP_FLAG,
    touch_data2: [0, 0, 0],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ds4ReportEx {
    pub thumb_lx: u8,
    pub thumb_ly: u8,
    pub thumb_rx: u8,
    pub thumb_ry: u8,
    pub buttons: u16,
    pub special: u8,
    pub trigger_l: u8,
    pub trigger_r: u8,
    pub timestamp: u16,
    pub battery_lvl: u8,
    pub gyro: [i16; 3],
    pub accel: [i16; 3],
    pub battery_lvl_special: u8,
    pub touch_packets_n: u8,
    pub current_touch: Ds4Touch,
    pub previous_touch: [Ds4Touch; 2],
}

impl Default for Ds4ReportEx {
    fn default() -> Self {
        Self {
            thumb_lx: 0x80,
            thumb_ly: 0x80,
            thumb_rx: 0x80,
            thumb_ry: 0x80,
            buttons: DS4_DPAD_NONE,
            special: 0,
            trigger_l: 0,
            trigger_r: 0,
            timestamp: 0,
            battery_lvl: 0xFF,
            gyro: [0, 0, 0],
            accel: [0, 0, 0],
            battery_lvl_special: 0x1A,
            touch_packets_n: 1,
            current_touch: DS4_TOUCH_UNUSED,
            previous_touch: [DS4_TOUCH_UNUSED, DS4_TOUCH_UNUSED],
        }
    }
}

fn mps2_to_ds4_accel(value: f32) -> i32 {
    ((value / EARTH_G) * ACCEL_COUNTS_PER_G) as i32
}

fn dps_to_ds4_gyro(value: f32) -> i32 {
    (value * GYRO_COUNTS_PER_DPS) as i32
}

fn apply_calibration(value: i32, bias: i32, scale: f32) -> i32 {
    ((value as f32 + bias as f32) / scale) as i32
}

fn clamp_to_i16(value: i32) -> i16 {
    value.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

pub fn ds4_dpad(flags: u32) -> u16 {
    if flags & buttons::DPAD_UP != 0 {
        if flags & buttons::DPAD_RIGHT != 0 {
            DS4_DPAD_NORTHEAST
        } else if flags & buttons::DPAD_LEFT != 0 {
            DS4_DPAD_NORTHWEST
        } else {
            DS4_DPAD_NORTH
        }
    } else if flags & buttons::DPAD_DOWN != 0 {
        if flags & buttons::DPAD_RIGHT != 0 {
            DS4_DPAD_SOUTHEAST
        } else if flags & buttons::DPAD_LEFT != 0 {
            DS4_DPAD_SOUTHWEST
        } else {
            DS4_DPAD_SOUTH
        }
    } else if flags & buttons::DPAD_RIGHT != 0 {
        DS4_DPAD_EAST
    } else if flags & buttons::DPAD_LEFT != 0 {
        DS4_DPAD_WEST
    } else {
        DS4_DPAD_NONE
    }
}

pub fn ds4_buttons(state: &GamepadState) -> u16 {
    let flags = state.button_flags;
    let mapping = [
        (buttons::LEFT_STICK, DS4_BUTTON_THUMB_LEFT),
        (buttons::RIGHT_STICK, DS4_BUTTON_THUMB_RIGHT),
        (buttons::LEFT_BUTTON, DS4_BUTTON_SHOULDER_LEFT),
        (buttons::RIGHT_BUTTON, DS4_BUTTON_SHOULDER_RIGHT),
        (buttons::START, DS4_BUTTON_OPTIONS),
        (buttons::BACK, DS4_BUTTON_SHARE),
        (buttons::A, DS4_BUTTON_CROSS),
        (buttons::B, DS4_BUTTON_CIRCLE),
        (buttons::X, DS4_BUTTON_SQUARE),
        (buttons::Y, DS4_BUTTON_TRIANGLE),
    ];
    let mut result = 0u16;
    for (flag, ds4_button) in mapping {
        if flags & flag != 0 {
            result |= ds4_button;
        }
    }
    if state.lt > 0 {
        result |= DS4_BUTTON_TRIGGER_LEFT;
    }
    if state.rt > 0 {
        result |= DS4_BUTTON_TRIGGER_RIGHT;
    }
    result
}

pub fn ds4_special_buttons(state: &GamepadState, back_as_touchpad_click: bool) -> u8 {
    let flags = state.button_flags;
    let mut result = 0u8;
    if flags & buttons::HOME != 0 {
        result |= DS4_SPECIAL_BUTTON_PS;
    }
    if flags & (buttons::TOUCHPAD_BUTTON | buttons::MISC_BUTTON) != 0 {
        result |= DS4_SPECIAL_BUTTON_TOUCHPAD;
    }
    if back_as_touchpad_click && flags & buttons::BACK != 0 {
        result |= DS4_SPECIAL_BUTTON_TOUCHPAD;
    }
    result
}

pub fn to_ds4_stick_x(value: i16) -> u8 {
    ((i32::from(value) + i32::from(u16::MAX) / 2 + 1) / 257) as u8
}

pub fn to_ds4_stick_y(value: i16) -> u8 {
    let scaled = -(i32::from(u16::MAX) / 2 + i32::from(value) - 1) / 257;
    if scaled == 0 { 0xFF } else { scaled as u8 }
}

impl Ds4ReportEx {
    pub fn with_initial_motion() -> Self {
        let mut report = Self::default();
        report.update_motion(LI_MOTION_TYPE_ACCEL, 0.0, EARTH_G, 0.0);
        report.update_motion(LI_MOTION_TYPE_GYRO, 0.0, 0.0, 0.0);
        report
    }

    pub fn update_state(&mut self, state: &GamepadState, back_as_touchpad_click: bool) {
        self.buttons = ds4_buttons(state) | ds4_dpad(state.button_flags);
        self.special = ds4_special_buttons(state, back_as_touchpad_click);
        self.trigger_l = state.lt;
        self.trigger_r = state.rt;
        self.thumb_lx = to_ds4_stick_x(state.ls_x);
        self.thumb_ly = to_ds4_stick_y(state.ls_y);
        self.thumb_rx = to_ds4_stick_x(state.rs_x);
        self.thumb_ry = to_ds4_stick_y(state.rs_y);
    }

    pub fn update_motion(&mut self, motion_type: u8, x: f32, y: f32, z: f32) {
        match motion_type {
            LI_MOTION_TYPE_ACCEL => {
                let raw = [
                    mps2_to_ds4_accel(x),
                    mps2_to_ds4_accel(y),
                    mps2_to_ds4_accel(z),
                ];
                self.accel = [
                    clamp_to_i16(apply_calibration(raw[0], -297, 1.010796)),
                    clamp_to_i16(apply_calibration(raw[1], -42, 1.014614)),
                    clamp_to_i16(apply_calibration(raw[2], -512, 1.024768)),
                ];
            }
            LI_MOTION_TYPE_GYRO => {
                let raw = [dps_to_ds4_gyro(x), dps_to_ds4_gyro(y), dps_to_ds4_gyro(z)];
                self.gyro = [
                    clamp_to_i16(apply_calibration(raw[0], 1, 0.977596)),
                    clamp_to_i16(apply_calibration(raw[1], 0, 0.972370)),
                    clamp_to_i16(apply_calibration(raw[2], 0, 0.971550)),
                ];
            }
            _ => {}
        }
    }

    pub fn update_battery(&mut self, battery: &GamepadBattery) {
        let mut status = self.battery_lvl_special;
        match battery.state {
            LI_BATTERY_STATE_CHARGING | LI_BATTERY_STATE_DISCHARGING => {
                if battery.state == LI_BATTERY_STATE_CHARGING {
                    status |= BATTERY_USB_CONNECTED;
                } else {
                    status &= !BATTERY_USB_CONNECTED;
                }
                if status & BATTERY_LEVEL_MASK > 0xA {
                    status = (status & !BATTERY_LEVEL_MASK) | 0x5;
                }
            }
            LI_BATTERY_STATE_FULL => {
                status = 0x1B;
                self.battery_lvl = 0xFF;
            }
            LI_BATTERY_STATE_NOT_PRESENT | LI_BATTERY_STATE_NOT_CHARGING => {
                status = 0x1F;
            }
            _ => {}
        }

        if battery.percentage != LI_BATTERY_PERCENTAGE_UNKNOWN {
            self.battery_lvl = (u32::from(battery.percentage) * 255 / 100) as u8;
            if status & BATTERY_USB_CONNECTED != 0 && status & BATTERY_LEVEL_MASK <= 0xA {
                let level = ((u32::from(battery.percentage) + 5) / 10) as u8;
                status = (status & !BATTERY_LEVEL_MASK) | level;
            }
        }
        self.battery_lvl_special = status;
    }

    pub fn advance_timestamp(&mut self, elapsed_nanoseconds: i64) {
        let ticks = (elapsed_nanoseconds / DS4_TIMESTAMP_UNIT_NANOSECONDS) as u16;
        self.timestamp = self.timestamp.wrapping_add(ticks);
    }

    pub fn to_report_buffer(&self) -> [u8; DS4_REPORT_EX_BUFFER_SIZE] {
        let mut buffer = [0u8; DS4_REPORT_EX_BUFFER_SIZE];
        buffer[0] = self.thumb_lx;
        buffer[1] = self.thumb_ly;
        buffer[2] = self.thumb_rx;
        buffer[3] = self.thumb_ry;
        buffer[4..6].copy_from_slice(&self.buttons.to_le_bytes());
        buffer[6] = self.special;
        buffer[7] = self.trigger_l;
        buffer[8] = self.trigger_r;
        buffer[9..11].copy_from_slice(&self.timestamp.to_le_bytes());
        buffer[11] = self.battery_lvl;
        for (index, value) in self.gyro.iter().enumerate() {
            buffer[12 + index * 2..14 + index * 2].copy_from_slice(&value.to_le_bytes());
        }
        for (index, value) in self.accel.iter().enumerate() {
            buffer[18 + index * 2..20 + index * 2].copy_from_slice(&value.to_le_bytes());
        }
        buffer[29] = self.battery_lvl_special;
        buffer[32] = self.touch_packets_n;
        buffer[33..42].copy_from_slice(&self.current_touch.to_bytes());
        buffer[42..51].copy_from_slice(&self.previous_touch[0].to_bytes());
        buffer[51..60].copy_from_slice(&self.previous_touch[1].to_bytes());
        buffer
    }
}

impl Ds4Touch {
    pub fn to_bytes(&self) -> [u8; 9] {
        [
            self.packet_counter,
            self.is_up_tracking_num1,
            self.touch_data1[0],
            self.touch_data1[1],
            self.touch_data1[2],
            self.is_up_tracking_num2,
            self.touch_data2[0],
            self.touch_data2[1],
            self.touch_data2[2],
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ds4TouchSlots {
    pointer_id_map: BTreeMap<u32, u8>,
    available_pointers: u8,
}

impl Default for Ds4TouchSlots {
    fn default() -> Self {
        Self {
            pointer_id_map: BTreeMap::new(),
            available_pointers: 0x3,
        }
    }
}

fn pack_touch_data(x: f32, y: f32) -> [u8; 3] {
    let x = (x * DS4_TOUCHPAD_WIDTH) as u16;
    let y = (y * DS4_TOUCHPAD_HEIGHT) as u16;
    [
        (x & 0xFF) as u8,
        (((x >> 8) & 0x0F) | ((y & 0x0F) << 4)) as u8,
        ((y >> 4) & 0xFF) as u8,
    ]
}

impl Ds4TouchSlots {
    pub fn available_pointers(&self) -> u8 {
        self.available_pointers
    }

    pub fn mapped_pointers(&self) -> usize {
        self.pointer_id_map.len()
    }

    pub fn slot_of(&self, pointer_id: u32) -> Option<u8> {
        self.pointer_id_map.get(&pointer_id).copied()
    }

    pub fn update(&mut self, report: &mut Ds4ReportEx, touch: &GamepadTouch) -> bool {
        let touch_report = &mut report.current_touch;
        let mut pointer_index = 0u8;
        match touch.event_type {
            LI_TOUCH_EVENT_DOWN => {
                if self.available_pointers & 0x1 != 0 {
                    pointer_index = 0;
                    self.pointer_id_map.insert(touch.pointer_id, pointer_index);
                    self.available_pointers &= !(1 << pointer_index);
                    touch_report.is_up_tracking_num1 &= !TOUCH_UP_FLAG;
                    touch_report.is_up_tracking_num1 =
                        touch_report.is_up_tracking_num1.wrapping_add(1);
                } else if self.available_pointers & 0x2 != 0 {
                    pointer_index = 1;
                    self.pointer_id_map.insert(touch.pointer_id, pointer_index);
                    self.available_pointers &= !(1 << pointer_index);
                    touch_report.is_up_tracking_num2 &= !TOUCH_UP_FLAG;
                    touch_report.is_up_tracking_num2 =
                        touch_report.is_up_tracking_num2.wrapping_add(1);
                } else {
                    tracing::warn!(
                        "No more free pointer indices! Did the client miss an touch up event?"
                    );
                    return false;
                }
            }
            LI_TOUCH_EVENT_CANCEL_ALL => {
                touch_report.is_up_tracking_num1 |= TOUCH_UP_FLAG;
                touch_report.is_up_tracking_num2 |= TOUCH_UP_FLAG;
                self.pointer_id_map.clear();
                self.available_pointers = 0x3;
            }
            event_type => {
                let Some(index) = self.pointer_id_map.get(&touch.pointer_id).copied() else {
                    tracing::warn!("Pointer ID not found! Did the client miss a touch down event?");
                    return false;
                };
                pointer_index = index;
                if event_type == LI_TOUCH_EVENT_UP || event_type == LI_TOUCH_EVENT_CANCEL {
                    self.pointer_id_map.remove(&touch.pointer_id);
                    if pointer_index == 0 {
                        touch_report.is_up_tracking_num1 |= TOUCH_UP_FLAG;
                    } else {
                        touch_report.is_up_tracking_num2 |= TOUCH_UP_FLAG;
                    }
                    self.available_pointers |= 1 << pointer_index;
                } else if event_type != LI_TOUCH_EVENT_MOVE {
                    tracing::warn!("Unsupported touch event for gamepad: {}", event_type);
                    return false;
                }
            }
        }

        let touch_data = pack_touch_data(touch.x, touch.y);
        touch_report.packet_counter = touch_report.packet_counter.wrapping_add(1);
        if touch.event_type != LI_TOUCH_EVENT_CANCEL_ALL {
            if pointer_index == 0 {
                touch_report.touch_data1 = touch_data;
            } else {
                touch_report.touch_data2 = touch_data;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meta_deck_platform::GamepadId;

    fn touch(event_type: u8, pointer_id: u32, x: f32, y: f32) -> GamepadTouch {
        GamepadTouch {
            id: GamepadId::default(),
            event_type,
            pointer_id,
            x,
            y,
            pressure: 1.0,
        }
    }

    fn fresh_touch_report() -> Ds4ReportEx {
        let mut report = Ds4ReportEx::default();
        report.current_touch.is_up_tracking_num1 = 0x80;
        report.current_touch.is_up_tracking_num2 = 0x80;
        report
    }

    fn battery(state: u8, percentage: u8) -> GamepadBattery {
        GamepadBattery {
            id: GamepadId::default(),
            state,
            percentage,
        }
    }

    #[test]
    fn default_report_matches_vigem_initial_report() {
        let report = Ds4ReportEx::default();
        assert_eq!(
            (
                report.thumb_lx,
                report.thumb_ly,
                report.thumb_rx,
                report.thumb_ry
            ),
            (0x80, 0x80, 0x80, 0x80)
        );
        assert_eq!(report.buttons, DS4_DPAD_NONE);
        assert_eq!(report.special, 0);
        assert_eq!((report.trigger_l, report.trigger_r), (0, 0));
        assert_eq!(report.timestamp, 0);
        assert_eq!(report.battery_lvl, 0xFF);
        assert_eq!(report.battery_lvl_special, 0x1A);
        assert_eq!(report.touch_packets_n, 1);
        assert_eq!(report.current_touch, DS4_TOUCH_UNUSED);
        assert_eq!(report.previous_touch, [DS4_TOUCH_UNUSED; 2]);
        assert_eq!(DS4_TOUCH_UNUSED.is_up_tracking_num1, 0x80);
        assert_eq!(DS4_TOUCH_UNUSED.is_up_tracking_num2, 0x80);
    }

    #[test]
    fn initial_motion_reports_one_g_on_the_y_axis_after_calibration() {
        let report = Ds4ReportEx::with_initial_motion();
        assert_eq!(report.accel, [-293, 8032, -499]);
        assert_eq!(report.gyro, [1, 0, 0]);
    }

    #[test]
    fn accelerometer_inverse_calibration() {
        let mut report = Ds4ReportEx::default();
        report.update_motion(LI_MOTION_TYPE_ACCEL, 1.0, 2.0, 3.0);
        assert_eq!(report.accel, [532, 1604, 1945]);
        report.update_motion(LI_MOTION_TYPE_ACCEL, -4.9, 9.8, 0.5);
        assert_eq!(report.accel, [-4343, 8026, -92]);
    }

    #[test]
    fn gyroscope_inverse_calibration() {
        let mut report = Ds4ReportEx::default();
        report.update_motion(LI_MOTION_TYPE_GYRO, 10.0, -20.5, 100.0);
        assert_eq!(report.gyro, [164, -337, 1646]);
    }

    #[test]
    fn motion_values_are_clamped_to_sixteen_bits() {
        let mut report = Ds4ReportEx::default();
        report.update_motion(LI_MOTION_TYPE_ACCEL, 1000.0, -1000.0, 0.0);
        assert_eq!(report.accel[0], i16::MAX);
        assert_eq!(report.accel[1], i16::MIN);
        report.update_motion(LI_MOTION_TYPE_GYRO, 5000.0, -5000.0, 0.0);
        assert_eq!(report.gyro[0], i16::MAX);
        assert_eq!(report.gyro[1], i16::MIN);
    }

    #[test]
    fn motion_of_one_kind_does_not_touch_the_other_and_unknown_types_are_ignored() {
        let mut report = Ds4ReportEx::with_initial_motion();
        let before = report;
        report.update_motion(0x55, 9.0, 9.0, 9.0);
        assert_eq!(report, before);
        report.update_motion(LI_MOTION_TYPE_GYRO, 10.0, 0.0, 0.0);
        assert_eq!(report.accel, before.accel);
    }

    #[test]
    fn calibration_inverse_round_trips_through_vigem_calibration() {
        for target in [-20000i32, -1234, -1, 0, 1, 777, 15000] {
            let stored = apply_calibration(target, -297, 1.010796);
            let driver_value = (stored as f32 * 1.010796 - (-297) as f32) as i32;
            assert!(
                (driver_value - target).abs() <= 2,
                "target {target} stored {stored}"
            );
        }
    }

    #[test]
    fn stick_axis_conversion_matches_reference_integer_math() {
        let expected_x = [
            (-32768, 0),
            (-16384, 63),
            (-1, 127),
            (0, 127),
            (1, 127),
            (16384, 191),
            (32767, 255),
        ];
        for (input, output) in expected_x {
            assert_eq!(to_ds4_stick_x(input), output, "x {input}");
        }
        let expected_y = [
            (-32768, 255),
            (-16384, 193),
            (-1, 129),
            (0, 129),
            (1, 129),
            (16384, 65),
            (32767, 2),
        ];
        for (input, output) in expected_y {
            assert_eq!(to_ds4_stick_y(input), output, "y {input}");
        }
    }

    #[test]
    fn dpad_directions_cover_every_combination() {
        let up = buttons::DPAD_UP;
        let down = buttons::DPAD_DOWN;
        let left = buttons::DPAD_LEFT;
        let right = buttons::DPAD_RIGHT;
        assert_eq!(ds4_dpad(0), DS4_DPAD_NONE);
        assert_eq!(ds4_dpad(up), DS4_DPAD_NORTH);
        assert_eq!(ds4_dpad(up | right), DS4_DPAD_NORTHEAST);
        assert_eq!(ds4_dpad(up | left), DS4_DPAD_NORTHWEST);
        assert_eq!(ds4_dpad(down), DS4_DPAD_SOUTH);
        assert_eq!(ds4_dpad(down | right), DS4_DPAD_SOUTHEAST);
        assert_eq!(ds4_dpad(down | left), DS4_DPAD_SOUTHWEST);
        assert_eq!(ds4_dpad(right), DS4_DPAD_EAST);
        assert_eq!(ds4_dpad(left), DS4_DPAD_WEST);
        assert_eq!(ds4_dpad(up | down), DS4_DPAD_NORTH);
        assert_eq!(ds4_dpad(left | right), DS4_DPAD_EAST);
    }

    #[test]
    fn face_shoulder_and_stick_buttons() {
        let state = GamepadState {
            button_flags: buttons::A | buttons::B | buttons::X | buttons::Y,
            ..GamepadState::default()
        };
        assert_eq!(
            ds4_buttons(&state),
            DS4_BUTTON_CROSS | DS4_BUTTON_CIRCLE | DS4_BUTTON_SQUARE | DS4_BUTTON_TRIANGLE
        );
        let state = GamepadState {
            button_flags: buttons::LEFT_BUTTON
                | buttons::RIGHT_BUTTON
                | buttons::LEFT_STICK
                | buttons::RIGHT_STICK
                | buttons::START
                | buttons::BACK,
            ..GamepadState::default()
        };
        assert_eq!(
            ds4_buttons(&state),
            DS4_BUTTON_SHOULDER_LEFT
                | DS4_BUTTON_SHOULDER_RIGHT
                | DS4_BUTTON_THUMB_LEFT
                | DS4_BUTTON_THUMB_RIGHT
                | DS4_BUTTON_OPTIONS
                | DS4_BUTTON_SHARE
        );
    }

    #[test]
    fn analog_triggers_press_digital_trigger_buttons() {
        let state = GamepadState {
            lt: 1,
            ..GamepadState::default()
        };
        assert_eq!(ds4_buttons(&state), DS4_BUTTON_TRIGGER_LEFT);
        let state = GamepadState {
            rt: 255,
            ..GamepadState::default()
        };
        assert_eq!(ds4_buttons(&state), DS4_BUTTON_TRIGGER_RIGHT);
        assert_eq!(ds4_buttons(&GamepadState::default()), 0);
    }

    #[test]
    fn special_buttons_follow_home_touchpad_and_back_rules() {
        let home = GamepadState {
            button_flags: buttons::HOME,
            ..GamepadState::default()
        };
        assert_eq!(ds4_special_buttons(&home, true), DS4_SPECIAL_BUTTON_PS);
        let touchpad = GamepadState {
            button_flags: buttons::TOUCHPAD_BUTTON,
            ..GamepadState::default()
        };
        assert_eq!(
            ds4_special_buttons(&touchpad, false),
            DS4_SPECIAL_BUTTON_TOUCHPAD
        );
        let misc = GamepadState {
            button_flags: buttons::MISC_BUTTON,
            ..GamepadState::default()
        };
        assert_eq!(
            ds4_special_buttons(&misc, false),
            DS4_SPECIAL_BUTTON_TOUCHPAD
        );
        let back = GamepadState {
            button_flags: buttons::BACK,
            ..GamepadState::default()
        };
        assert_eq!(
            ds4_special_buttons(&back, true),
            DS4_SPECIAL_BUTTON_TOUCHPAD
        );
        assert_eq!(ds4_special_buttons(&back, false), 0);
        let both = GamepadState {
            button_flags: buttons::HOME | buttons::BACK,
            ..GamepadState::default()
        };
        assert_eq!(
            ds4_special_buttons(&both, true),
            DS4_SPECIAL_BUTTON_PS | DS4_SPECIAL_BUTTON_TOUCHPAD
        );
    }

    #[test]
    fn update_state_fills_sticks_triggers_buttons_and_special() {
        let state = GamepadState {
            button_flags: buttons::A | buttons::DPAD_UP | buttons::HOME,
            lt: 10,
            rt: 20,
            ls_x: 32767,
            ls_y: 32767,
            rs_x: -32768,
            rs_y: -32768,
        };
        let mut report = Ds4ReportEx::default();
        report.update_state(&state, true);
        assert_eq!(
            report.buttons,
            DS4_BUTTON_CROSS | DS4_BUTTON_TRIGGER_LEFT | DS4_BUTTON_TRIGGER_RIGHT | DS4_DPAD_NORTH
        );
        assert_eq!(report.special, DS4_SPECIAL_BUTTON_PS);
        assert_eq!((report.trigger_l, report.trigger_r), (10, 20));
        assert_eq!((report.thumb_lx, report.thumb_ly), (255, 2));
        assert_eq!((report.thumb_rx, report.thumb_ry), (0, 255));
    }

    #[test]
    fn default_report_serializes_to_the_vigem_initial_buffer() {
        let buffer = Ds4ReportEx::default().to_report_buffer();
        let mut expected = [0u8; 63];
        expected[0..4].copy_from_slice(&[0x80, 0x80, 0x80, 0x80]);
        expected[4] = 0x08;
        expected[11] = 0xFF;
        expected[29] = 0x1A;
        expected[32] = 1;
        expected[34] = 0x80;
        expected[38] = 0x80;
        expected[43] = 0x80;
        expected[47] = 0x80;
        expected[52] = 0x80;
        expected[56] = 0x80;
        assert_eq!(buffer, expected);
    }

    #[test]
    fn report_serialization_uses_little_endian_fields_at_the_driver_offsets() {
        let mut report = Ds4ReportEx {
            buttons: 0x1234,
            special: 3,
            trigger_l: 7,
            trigger_r: 8,
            timestamp: 0xABCD,
            battery_lvl: 9,
            gyro: [-2, 0x0102, 3],
            accel: [4, -5, 0x0607],
            battery_lvl_special: 0x1B,
            touch_packets_n: 2,
            ..Ds4ReportEx::default()
        };
        report.current_touch.packet_counter = 0x11;
        report.current_touch.touch_data1 = [1, 2, 3];
        report.current_touch.touch_data2 = [4, 5, 6];
        report.previous_touch[0].packet_counter = 0x21;
        report.previous_touch[1].packet_counter = 0x31;
        let buffer = report.to_report_buffer();
        assert_eq!(&buffer[4..6], &[0x34, 0x12]);
        assert_eq!(&buffer[6..9], &[3, 7, 8]);
        assert_eq!(&buffer[9..11], &[0xCD, 0xAB]);
        assert_eq!(buffer[11], 9);
        assert_eq!(&buffer[12..18], &[0xFE, 0xFF, 0x02, 0x01, 0x03, 0x00]);
        assert_eq!(&buffer[18..24], &[0x04, 0x00, 0xFB, 0xFF, 0x07, 0x06]);
        assert_eq!(&buffer[24..29], &[0, 0, 0, 0, 0]);
        assert_eq!(buffer[29], 0x1B);
        assert_eq!(&buffer[30..32], &[0, 0]);
        assert_eq!(buffer[32], 2);
        assert_eq!(buffer[33], 0x11);
        assert_eq!(&buffer[35..38], &[1, 2, 3]);
        assert_eq!(&buffer[39..42], &[4, 5, 6]);
        assert_eq!(buffer[42], 0x21);
        assert_eq!(buffer[51], 0x31);
        assert_eq!(&buffer[60..63], &[0, 0, 0]);
    }

    #[test]
    fn timestamp_advances_in_5333_nanosecond_units_and_wraps() {
        let mut report = Ds4ReportEx::default();
        report.advance_timestamp(5333 * 10 + 100);
        assert_eq!(report.timestamp, 10);
        report.timestamp = u16::MAX;
        report.advance_timestamp(5333 * 3);
        assert_eq!(report.timestamp, 2);
        report.advance_timestamp(0);
        assert_eq!(report.timestamp, 2);
    }

    #[test]
    fn touch_allocates_both_slots_and_packs_coordinates_in_wire_order() {
        let mut report = fresh_touch_report();
        let mut slots = Ds4TouchSlots::default();
        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 10, 1.0, 1.0)));
        assert_eq!(slots.slot_of(10), Some(0));
        assert_eq!(slots.available_pointers(), 0x2);
        assert_eq!(report.current_touch.is_up_tracking_num1, 1);
        assert_eq!(report.current_touch.touch_data1, [0x80, 0xF7, 0x3A]);

        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 20, 0.5, 0.5)));
        assert_eq!(slots.slot_of(20), Some(1));
        assert_eq!(slots.available_pointers(), 0);
        assert_eq!(report.current_touch.is_up_tracking_num2, 1);
        assert_eq!(report.current_touch.touch_data2, [0xC0, 0x73, 0x1D]);
        assert_eq!(report.current_touch.packet_counter, 2);

        assert!(!slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 30, 0.0, 0.0)));
        assert_eq!(slots.mapped_pointers(), 2);
        assert_eq!(report.current_touch.packet_counter, 2);
    }

    #[test]
    fn touch_moves_releases_cancels_and_reuses_the_correct_slot() {
        let mut report = fresh_touch_report();
        let mut slots = Ds4TouchSlots::default();
        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 10, 0.0, 0.0)));
        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 20, 0.0, 0.0)));
        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_MOVE, 20, 1.0, 1.0)));
        assert_eq!(report.current_touch.touch_data2[0], 0x80);
        assert_eq!(report.current_touch.touch_data1[0], 0);
        assert_eq!(slots.available_pointers(), 0);

        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_UP, 10, 0.0, 0.0)));
        assert_eq!(report.current_touch.is_up_tracking_num1, 0x81);
        assert_eq!(slots.available_pointers(), 0x1);
        assert_eq!(slots.slot_of(10), None);

        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_CANCEL, 20, 0.0, 0.0)));
        assert_eq!(report.current_touch.is_up_tracking_num2, 0x81);
        assert_eq!(slots.available_pointers(), 0x3);
        assert_eq!(slots.mapped_pointers(), 0);

        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 30, 0.0, 0.0)));
        assert_eq!(slots.slot_of(30), Some(0));
        assert_eq!(report.current_touch.is_up_tracking_num1, 2);
    }

    #[test]
    fn touch_cancel_all_preserves_coordinates_and_releases_both_slots() {
        let mut report = fresh_touch_report();
        let mut slots = Ds4TouchSlots::default();
        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 10, 1.0, 1.0)));
        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 20, 0.5, 0.5)));
        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_CANCEL_ALL, 0, 0.0, 0.0)));
        assert_eq!(report.current_touch.is_up_tracking_num1, 0x81);
        assert_eq!(report.current_touch.is_up_tracking_num2, 0x81);
        assert_eq!(report.current_touch.touch_data1[0], 0x80);
        assert_eq!(report.current_touch.touch_data2[0], 0xC0);
        assert_eq!(report.current_touch.packet_counter, 3);
        assert_eq!(slots.available_pointers(), 0x3);
        assert_eq!(slots.mapped_pointers(), 0);
    }

    #[test]
    fn touch_rejects_unknown_pointers_and_unsupported_events_without_updating_the_report() {
        let mut report = fresh_touch_report();
        let mut slots = Ds4TouchSlots::default();
        assert!(!slots.update(&mut report, &touch(LI_TOUCH_EVENT_MOVE, 10, 0.0, 0.0)));
        assert!(!slots.update(&mut report, &touch(LI_TOUCH_EVENT_UP, 10, 0.0, 0.0)));
        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 10, 0.0, 0.0)));
        assert!(!slots.update(&mut report, &touch(0xFF, 10, 0.0, 0.0)));
        assert_eq!(report.current_touch.packet_counter, 1);
        assert_eq!(report.current_touch.is_up_tracking_num1, 1);
        assert_eq!(slots.slot_of(10), Some(0));
    }

    #[test]
    fn touch_counters_wrap_like_bytes() {
        let mut report = fresh_touch_report();
        report.current_touch.packet_counter = 0xFF;
        report.current_touch.is_up_tracking_num1 = 0xFF;
        let mut slots = Ds4TouchSlots::default();
        assert!(slots.update(&mut report, &touch(LI_TOUCH_EVENT_DOWN, 10, 0.0, 0.0)));
        assert_eq!(report.current_touch.packet_counter, 0);
        assert_eq!(report.current_touch.is_up_tracking_num1, 0x80);
    }

    #[test]
    fn battery_cases_from_reference_tests() {
        let cases: [(u8, u8, u8, u8, u8); 17] = [
            (
                0x1F,
                LI_BATTERY_STATE_CHARGING,
                LI_BATTERY_PERCENTAGE_UNKNOWN,
                0x15,
                42,
            ),
            (
                0x1F,
                LI_BATTERY_STATE_DISCHARGING,
                LI_BATTERY_PERCENTAGE_UNKNOWN,
                0x05,
                42,
            ),
            (0x1F, LI_BATTERY_STATE_CHARGING, 75, 0x18, 191),
            (0x1F, LI_BATTERY_STATE_DISCHARGING, 75, 0x05, 191),
            (0x13, LI_BATTERY_STATE_CHARGING, 50, 0x15, 127),
            (
                0x13,
                LI_BATTERY_STATE_DISCHARGING,
                LI_BATTERY_PERCENTAGE_UNKNOWN,
                0x03,
                42,
            ),
            (
                0x13,
                LI_BATTERY_STATE_FULL,
                LI_BATTERY_PERCENTAGE_UNKNOWN,
                0x1B,
                255,
            ),
            (
                0x13,
                LI_BATTERY_STATE_NOT_PRESENT,
                LI_BATTERY_PERCENTAGE_UNKNOWN,
                0x1F,
                42,
            ),
            (0x13, LI_BATTERY_STATE_NOT_CHARGING, 50, 0x1F, 127),
            (0x13, 0, LI_BATTERY_PERCENTAGE_UNKNOWN, 0x13, 42),
            (0x03, 0, 50, 0x03, 127),
            (0x1B, 0, 75, 0x1B, 191),
            (0x13, 0, 0, 0x10, 0),
            (0x13, 0, 4, 0x10, 10),
            (0x13, 0, 5, 0x11, 12),
            (0x13, 0, 95, 0x1A, 242),
            (0x13, 0, 100, 0x1A, 255),
        ];
        for (initial, state, percentage, expected_status, expected_level) in cases {
            let mut report = Ds4ReportEx {
                battery_lvl_special: initial,
                battery_lvl: 42,
                ..Ds4ReportEx::default()
            };
            report.update_battery(&battery(state, percentage));
            assert_eq!(
                report.battery_lvl_special, expected_status,
                "status for initial {initial:#x} state {state} percentage {percentage}"
            );
            assert_eq!(
                report.battery_lvl, expected_level,
                "level for initial {initial:#x} state {state} percentage {percentage}"
            );
        }
    }
}
