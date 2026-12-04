pub mod buttons;
pub mod input;

pub use input::{
    Feedback, FeedbackSender, GamepadArrival, GamepadBattery, GamepadId, GamepadMotion,
    GamepadState, GamepadTouch, InputPlatform, PenInput, PlatformCaps, TouchInput, TouchPort,
};
