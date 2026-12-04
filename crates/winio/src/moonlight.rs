pub const SS_KBE_FLAG_NON_NORMALIZED: u8 = 0x01;

pub const BUTTON_LEFT: i32 = 0x01;
pub const BUTTON_MIDDLE: i32 = 0x02;
pub const BUTTON_RIGHT: i32 = 0x03;
pub const BUTTON_X1: i32 = 0x04;
pub const BUTTON_X2: i32 = 0x05;

pub const LI_TOUCH_EVENT_HOVER: u8 = 0x00;
pub const LI_TOUCH_EVENT_DOWN: u8 = 0x01;
pub const LI_TOUCH_EVENT_UP: u8 = 0x02;
pub const LI_TOUCH_EVENT_MOVE: u8 = 0x03;
pub const LI_TOUCH_EVENT_CANCEL: u8 = 0x04;
pub const LI_TOUCH_EVENT_BUTTON_ONLY: u8 = 0x05;
pub const LI_TOUCH_EVENT_HOVER_LEAVE: u8 = 0x06;
pub const LI_TOUCH_EVENT_CANCEL_ALL: u8 = 0x07;

pub const LI_ROT_UNKNOWN: u16 = 0xFFFF;
pub const LI_TILT_UNKNOWN: u8 = 0xFF;

pub const LI_TOOL_TYPE_UNKNOWN: u8 = 0x00;
pub const LI_TOOL_TYPE_PEN: u8 = 0x01;
pub const LI_TOOL_TYPE_ERASER: u8 = 0x02;

pub const LI_PEN_BUTTON_PRIMARY: u8 = 0x01;
pub const LI_PEN_BUTTON_SECONDARY: u8 = 0x02;
pub const LI_PEN_BUTTON_TERTIARY: u8 = 0x04;

pub const LI_CTYPE_UNKNOWN: u8 = 0x00;
pub const LI_CTYPE_XBOX: u8 = 0x01;
pub const LI_CTYPE_PS: u8 = 0x02;
pub const LI_CTYPE_NINTENDO: u8 = 0x03;
pub const LI_CTYPE_STEAM: u8 = 0x04;

pub const LI_CCAP_ANALOG_TRIGGERS: u16 = 0x01;
pub const LI_CCAP_RUMBLE: u16 = 0x02;
pub const LI_CCAP_TRIGGER_RUMBLE: u16 = 0x04;
pub const LI_CCAP_TOUCHPAD: u16 = 0x08;
pub const LI_CCAP_ACCEL: u16 = 0x10;
pub const LI_CCAP_GYRO: u16 = 0x20;
pub const LI_CCAP_BATTERY_STATE: u16 = 0x40;
pub const LI_CCAP_RGB_LED: u16 = 0x80;
pub const LI_CCAP_DUAL_TOUCHPAD: u16 = 0x100;

pub const LI_MOTION_TYPE_ACCEL: u8 = 0x01;
pub const LI_MOTION_TYPE_GYRO: u8 = 0x02;

pub const LI_BATTERY_STATE_UNKNOWN: u8 = 0x00;
pub const LI_BATTERY_STATE_NOT_PRESENT: u8 = 0x01;
pub const LI_BATTERY_STATE_DISCHARGING: u8 = 0x02;
pub const LI_BATTERY_STATE_CHARGING: u8 = 0x03;
pub const LI_BATTERY_STATE_NOT_CHARGING: u8 = 0x04;
pub const LI_BATTERY_STATE_FULL: u8 = 0x05;
pub const LI_BATTERY_PERCENTAGE_UNKNOWN: u8 = 0xFF;
