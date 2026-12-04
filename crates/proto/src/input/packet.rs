use crate::input::error::InputError;

pub const HEADER_SIZE: usize = 8;
pub const UTF8_TEXT_EVENT_MAX_COUNT: usize = 32;

pub const KEY_DOWN_EVENT_MAGIC: u32 = 0x0000_0003;
pub const KEY_UP_EVENT_MAGIC: u32 = 0x0000_0004;
pub const UTF8_TEXT_EVENT_MAGIC: u32 = 0x0000_0017;
pub const MOUSE_MOVE_REL_MAGIC_GEN5: u32 = 0x0000_0007;
pub const MOUSE_MOVE_ABS_MAGIC: u32 = 0x0000_0005;
pub const MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5: u32 = 0x0000_0008;
pub const MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5: u32 = 0x0000_0009;
pub const MULTI_CONTROLLER_MAGIC_GEN5: u32 = 0x0000_000C;
pub const SCROLL_MAGIC_GEN5: u32 = 0x0000_000A;
pub const SS_HSCROLL_MAGIC: u32 = 0x5500_0001;
pub const SS_TOUCH_MAGIC: u32 = 0x5500_0002;
pub const SS_PEN_MAGIC: u32 = 0x5500_0003;
pub const SS_CONTROLLER_ARRIVAL_MAGIC: u32 = 0x5500_0004;
pub const SS_CONTROLLER_TOUCH_MAGIC: u32 = 0x5500_0005;
pub const SS_CONTROLLER_MOTION_MAGIC: u32 = 0x5500_0006;
pub const SS_CONTROLLER_BATTERY_MAGIC: u32 = 0x5500_0007;

pub const REL_MOUSE_MOVE_SIZE: usize = 12;
pub const ABS_MOUSE_MOVE_SIZE: usize = 18;
pub const MOUSE_BUTTON_SIZE: usize = 9;
pub const SCROLL_SIZE: usize = 14;
pub const HSCROLL_SIZE: usize = 10;
pub const KEYBOARD_SIZE: usize = 14;
pub const MULTI_CONTROLLER_SIZE: usize = 34;
pub const TOUCH_SIZE: usize = 36;
pub const PEN_SIZE: usize = 36;
pub const CONTROLLER_ARRIVAL_SIZE: usize = 16;
pub const CONTROLLER_TOUCH_SIZE: usize = 28;
pub const CONTROLLER_MOTION_SIZE: usize = 24;
pub const CONTROLLER_BATTERY_SIZE: usize = 12;

pub const LI_TOUCH_EVENT_HOVER: u8 = 0x00;
pub const LI_TOUCH_EVENT_DOWN: u8 = 0x01;
pub const LI_TOUCH_EVENT_UP: u8 = 0x02;
pub const LI_TOUCH_EVENT_MOVE: u8 = 0x03;
pub const LI_TOUCH_EVENT_CANCEL: u8 = 0x04;
pub const LI_TOUCH_EVENT_BUTTON_ONLY: u8 = 0x05;
pub const LI_TOUCH_EVENT_HOVER_LEAVE: u8 = 0x06;
pub const LI_TOUCH_EVENT_CANCEL_ALL: u8 = 0x07;
pub const LI_ROT_UNKNOWN: u16 = 0xFFFF;

pub const BUTTON_LEFT: u8 = 0x01;
pub const BUTTON_MIDDLE: u8 = 0x02;
pub const BUTTON_RIGHT: u8 = 0x03;
pub const BUTTON_X1: u8 = 0x04;
pub const BUTTON_X2: u8 = 0x05;

pub const MODIFIER_SHIFT: u8 = 0x01;
pub const MODIFIER_CTRL: u8 = 0x02;
pub const MODIFIER_ALT: u8 = 0x04;
pub const MODIFIER_META: u8 = 0x08;
pub const MODIFIER_EXTENDED: u8 = 0x10;

pub fn be_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("4 byte slice"))
}

pub fn be_i16(bytes: &[u8], offset: usize) -> i16 {
    i16::from_be_bytes(bytes[offset..offset + 2].try_into().expect("2 byte slice"))
}

pub fn le_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 byte slice"))
}

pub fn le_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("2 byte slice"))
}

pub fn le_i16(bytes: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("2 byte slice"))
}

pub fn le_f32(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 byte slice"))
}

pub fn magic(bytes: &[u8]) -> u32 {
    le_u32(bytes, 4)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardPacket {
    pub release: bool,
    pub flags: u8,
    pub key_code: i16,
    pub modifiers: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MultiControllerPacket {
    pub controller_number: i16,
    pub active_gamepad_mask: i16,
    pub button_flags: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub left_stick_x: i16,
    pub left_stick_y: i16,
    pub right_stick_x: i16,
    pub right_stick_y: i16,
    pub button_flags2: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TouchPacket {
    pub event_type: u8,
    pub rotation: u16,
    pub pointer_id: u32,
    pub x: f32,
    pub y: f32,
    pub pressure_or_distance: f32,
    pub contact_area_major: f32,
    pub contact_area_minor: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PenPacket {
    pub event_type: u8,
    pub tool_type: u8,
    pub pen_buttons: u8,
    pub x: f32,
    pub y: f32,
    pub pressure_or_distance: f32,
    pub rotation: u16,
    pub tilt: u8,
    pub contact_area_major: f32,
    pub contact_area_minor: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControllerArrivalPacket {
    pub controller_number: u8,
    pub controller_type: u8,
    pub capabilities: u16,
    pub supported_button_flags: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControllerTouchPacket {
    pub controller_number: u8,
    pub event_type: u8,
    pub touchpad_index: u8,
    pub pointer_id: u32,
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControllerMotionPacket {
    pub controller_number: u8,
    pub motion_type: u8,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControllerBatteryPacket {
    pub controller_number: u8,
    pub battery_state: u8,
    pub battery_percentage: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputPacket<'a> {
    RelativeMouse {
        delta_x: i16,
        delta_y: i16,
    },
    AbsoluteMouse {
        x: i16,
        y: i16,
        width: i16,
        height: i16,
    },
    MouseButton {
        release: bool,
        button: u8,
    },
    Scroll {
        amount: i16,
    },
    HorizontalScroll {
        amount: i16,
    },
    Keyboard(KeyboardPacket),
    Unicode {
        text: &'a [u8],
    },
    MultiController(MultiControllerPacket),
    Touch(TouchPacket),
    Pen(PenPacket),
    ControllerArrival(ControllerArrivalPacket),
    ControllerTouch(ControllerTouchPacket),
    ControllerMotion(ControllerMotionPacket),
    ControllerBattery(ControllerBatteryPacket),
    Unhandled {
        magic: u32,
    },
}

fn fixed_size(magic: u32) -> Option<usize> {
    match magic {
        MOUSE_MOVE_REL_MAGIC_GEN5 => Some(REL_MOUSE_MOVE_SIZE),
        MOUSE_MOVE_ABS_MAGIC => Some(ABS_MOUSE_MOVE_SIZE),
        MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5 | MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5 => {
            Some(MOUSE_BUTTON_SIZE)
        }
        SCROLL_MAGIC_GEN5 => Some(SCROLL_SIZE),
        SS_HSCROLL_MAGIC => Some(HSCROLL_SIZE),
        KEY_DOWN_EVENT_MAGIC | KEY_UP_EVENT_MAGIC => Some(KEYBOARD_SIZE),
        MULTI_CONTROLLER_MAGIC_GEN5 => Some(MULTI_CONTROLLER_SIZE),
        SS_TOUCH_MAGIC => Some(TOUCH_SIZE),
        SS_PEN_MAGIC => Some(PEN_SIZE),
        SS_CONTROLLER_ARRIVAL_MAGIC => Some(CONTROLLER_ARRIVAL_SIZE),
        SS_CONTROLLER_TOUCH_MAGIC => Some(CONTROLLER_TOUCH_SIZE),
        SS_CONTROLLER_MOTION_MAGIC => Some(CONTROLLER_MOTION_SIZE),
        SS_CONTROLLER_BATTERY_MAGIC => Some(CONTROLLER_BATTERY_SIZE),
        _ => None,
    }
}

pub fn validate(bytes: &[u8]) -> Result<u32, InputError> {
    if bytes.len() < HEADER_SIZE {
        return Err(InputError::TooShort(bytes.len()));
    }

    let declared = be_u32(bytes, 0);
    let magic = magic(bytes);
    let malformed = InputError::Malformed {
        magic,
        declared,
        actual: bytes.len(),
    };

    if declared < 4 || declared as usize > bytes.len() - 4 {
        return Err(malformed);
    }

    if magic == UTF8_TEXT_EVENT_MAGIC {
        if declared as usize - 4 > UTF8_TEXT_EVENT_MAX_COUNT {
            return Err(malformed);
        }
        return Ok(magic);
    }

    if let Some(size) = fixed_size(magic)
        && (declared as usize != size - 4 || bytes.len() < size)
    {
        return Err(malformed);
    }
    Ok(magic)
}

impl<'a> InputPacket<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, InputError> {
        let magic = validate(bytes)?;
        Ok(match magic {
            MOUSE_MOVE_REL_MAGIC_GEN5 => InputPacket::RelativeMouse {
                delta_x: be_i16(bytes, 8),
                delta_y: be_i16(bytes, 10),
            },
            MOUSE_MOVE_ABS_MAGIC => InputPacket::AbsoluteMouse {
                x: be_i16(bytes, 8),
                y: be_i16(bytes, 10),
                width: be_i16(bytes, 14),
                height: be_i16(bytes, 16),
            },
            MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5 | MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5 => {
                InputPacket::MouseButton {
                    release: magic == MOUSE_BUTTON_UP_EVENT_MAGIC_GEN5,
                    button: bytes[8],
                }
            }
            SCROLL_MAGIC_GEN5 => InputPacket::Scroll {
                amount: be_i16(bytes, 8),
            },
            SS_HSCROLL_MAGIC => InputPacket::HorizontalScroll {
                amount: be_i16(bytes, 8),
            },
            KEY_DOWN_EVENT_MAGIC | KEY_UP_EVENT_MAGIC => InputPacket::Keyboard(KeyboardPacket {
                release: magic == KEY_UP_EVENT_MAGIC,
                flags: bytes[8],
                key_code: le_i16(bytes, 9),
                modifiers: bytes[11] as i8,
            }),
            UTF8_TEXT_EVENT_MAGIC => {
                let length = be_u32(bytes, 0) as usize - 4;
                InputPacket::Unicode {
                    text: &bytes[HEADER_SIZE..HEADER_SIZE + length],
                }
            }
            MULTI_CONTROLLER_MAGIC_GEN5 => InputPacket::MultiController(MultiControllerPacket {
                controller_number: le_i16(bytes, 10),
                active_gamepad_mask: le_i16(bytes, 12),
                button_flags: le_u16(bytes, 16),
                left_trigger: bytes[18],
                right_trigger: bytes[19],
                left_stick_x: le_i16(bytes, 20),
                left_stick_y: le_i16(bytes, 22),
                right_stick_x: le_i16(bytes, 24),
                right_stick_y: le_i16(bytes, 26),
                button_flags2: le_u16(bytes, 30),
            }),
            SS_TOUCH_MAGIC => InputPacket::Touch(TouchPacket {
                event_type: bytes[8],
                rotation: le_u16(bytes, 10),
                pointer_id: le_u32(bytes, 12),
                x: le_f32(bytes, 16),
                y: le_f32(bytes, 20),
                pressure_or_distance: le_f32(bytes, 24),
                contact_area_major: le_f32(bytes, 28),
                contact_area_minor: le_f32(bytes, 32),
            }),
            SS_PEN_MAGIC => InputPacket::Pen(PenPacket {
                event_type: bytes[8],
                tool_type: bytes[9],
                pen_buttons: bytes[10],
                x: le_f32(bytes, 12),
                y: le_f32(bytes, 16),
                pressure_or_distance: le_f32(bytes, 20),
                rotation: le_u16(bytes, 24),
                tilt: bytes[26],
                contact_area_major: le_f32(bytes, 28),
                contact_area_minor: le_f32(bytes, 32),
            }),
            SS_CONTROLLER_ARRIVAL_MAGIC => {
                InputPacket::ControllerArrival(ControllerArrivalPacket {
                    controller_number: bytes[8],
                    controller_type: bytes[9],
                    capabilities: le_u16(bytes, 10),
                    supported_button_flags: le_u32(bytes, 12),
                })
            }
            SS_CONTROLLER_TOUCH_MAGIC => InputPacket::ControllerTouch(ControllerTouchPacket {
                controller_number: bytes[8],
                event_type: bytes[9],
                touchpad_index: bytes[11],
                pointer_id: le_u32(bytes, 12),
                x: le_f32(bytes, 16),
                y: le_f32(bytes, 20),
                pressure: le_f32(bytes, 24),
            }),
            SS_CONTROLLER_MOTION_MAGIC => InputPacket::ControllerMotion(ControllerMotionPacket {
                controller_number: bytes[8],
                motion_type: bytes[9],
                x: le_f32(bytes, 12),
                y: le_f32(bytes, 16),
                z: le_f32(bytes, 20),
            }),
            SS_CONTROLLER_BATTERY_MAGIC => {
                InputPacket::ControllerBattery(ControllerBatteryPacket {
                    controller_number: bytes[8],
                    battery_state: bytes[9],
                    battery_percentage: bytes[10],
                })
            }
            other => InputPacket::Unhandled { magic: other },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(size: usize, magic: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&((size - 4) as u32).to_be_bytes());
        bytes.extend_from_slice(&magic.to_le_bytes());
        bytes
    }

    #[test]
    fn rejects_short_and_inconsistent_headers() {
        assert_eq!(validate(&[0; 7]), Err(InputError::TooShort(7)));
        assert!(matches!(
            validate(&[0, 0, 0, 3, 7, 0, 0, 0]),
            Err(InputError::Malformed { declared: 3, .. })
        ));
        assert!(matches!(
            validate(&[0, 0, 0, 9, 7, 0, 0, 0]),
            Err(InputError::Malformed { declared: 9, .. })
        ));
    }

    #[test]
    fn fixed_packets_need_exact_declared_size_and_enough_bytes() {
        let mut bytes = header(REL_MOUSE_MOVE_SIZE, MOUSE_MOVE_REL_MAGIC_GEN5);
        bytes.extend_from_slice(&[0, 1, 0, 2]);
        assert_eq!(validate(&bytes), Ok(MOUSE_MOVE_REL_MAGIC_GEN5));

        bytes.extend_from_slice(&[0; 3]);
        assert_eq!(validate(&bytes), Ok(MOUSE_MOVE_REL_MAGIC_GEN5));

        let truncated = &bytes[..REL_MOUSE_MOVE_SIZE - 1];
        assert!(matches!(
            validate(truncated),
            Err(InputError::Malformed { .. })
        ));

        let mut wrong_declared = bytes.clone();
        wrong_declared[3] = 9;
        assert!(matches!(
            validate(&wrong_declared),
            Err(InputError::Malformed { declared: 9, .. })
        ));
    }

    #[test]
    fn unicode_packets_are_limited_to_32_bytes() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(4u32 + 32).to_be_bytes());
        bytes.extend_from_slice(&UTF8_TEXT_EVENT_MAGIC.to_le_bytes());
        bytes.extend_from_slice(&[b'a'; 32]);
        assert!(validate(&bytes).is_ok());

        let mut too_long = Vec::new();
        too_long.extend_from_slice(&(4u32 + 33).to_be_bytes());
        too_long.extend_from_slice(&UTF8_TEXT_EVENT_MAGIC.to_le_bytes());
        too_long.extend_from_slice(&[b'a'; 33]);
        assert!(matches!(
            validate(&too_long),
            Err(InputError::Malformed { .. })
        ));

        match InputPacket::parse(&bytes).unwrap() {
            InputPacket::Unicode { text } => assert_eq!(text, &[b'a'; 32]),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn unknown_magic_is_valid_but_unhandled() {
        let bytes = [0, 0, 0, 4, 0x0d, 0, 0, 0];
        assert_eq!(
            InputPacket::parse(&bytes),
            Ok(InputPacket::Unhandled { magic: 0x0d })
        );
    }

    #[test]
    fn struct_sizes_follow_the_packed_layouts() {
        assert_eq!(REL_MOUSE_MOVE_SIZE, 8 + 2 + 2);
        assert_eq!(ABS_MOUSE_MOVE_SIZE, 8 + 5 * 2);
        assert_eq!(MOUSE_BUTTON_SIZE, 8 + 1);
        assert_eq!(SCROLL_SIZE, 8 + 3 * 2);
        assert_eq!(HSCROLL_SIZE, 8 + 2);
        assert_eq!(KEYBOARD_SIZE, 8 + 1 + 2 + 1 + 2);
        assert_eq!(MULTI_CONTROLLER_SIZE, 8 + 4 * 2 + 2 + 2 + 8 + 3 * 2);
        assert_eq!(TOUCH_SIZE, 8 + 1 + 1 + 2 + 4 + 5 * 4);
        assert_eq!(PEN_SIZE, 8 + 4 + 3 * 4 + 2 + 2 + 2 * 4);
        assert_eq!(CONTROLLER_ARRIVAL_SIZE, 8 + 1 + 1 + 2 + 4);
        assert_eq!(CONTROLLER_TOUCH_SIZE, 8 + 4 + 4 + 3 * 4);
        assert_eq!(CONTROLLER_MOTION_SIZE, 8 + 2 + 2 + 3 * 4);
        assert_eq!(CONTROLLER_BATTERY_SIZE, 8 + 4);
    }
}
