use meta_deck_platform::{
    FeedbackSender, GamepadArrival, GamepadBattery, GamepadId, GamepadMotion, GamepadState,
    GamepadTouch, InputPlatform, PenInput, PlatformCaps, TouchInput, TouchPort,
};

use crate::display_geometry::ensure_per_monitor_dpi_awareness;
use crate::gamepad_select::{GamepadChoice, SelectionRules};
use crate::ime_mode::{self, FocusInputMethod, LatinSwitch};
use crate::keyboard::{KeyboardEvent, WIN32_KEY_LOOKUP, keyboard_input, text_inputs};
use crate::mouse::{
    MouseGeometry, absolute_move_input, button_input, horizontal_scroll_input, relative_move_input,
    vertical_scroll_input,
};
use crate::pen_tablet::PenTablet;
use crate::send_input::{cursor_position, send_inputs};
use crate::synthetic_pointer::synthetic_pointer_available;
use crate::touchscreen::Touchscreen;
use crate::vigem_bus::GamepadBus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinInputConfig {
    pub gamepad: GamepadChoice,
    pub ds4_back_as_touchpad_click: bool,
    pub motion_as_ds4: bool,
    pub touchpad_as_ds4: bool,
    pub always_send_scancodes: bool,
    pub native_pen_touch: bool,
    pub controller: bool,
}

impl Default for WinInputConfig {
    fn default() -> Self {
        Self {
            gamepad: GamepadChoice::Auto,
            ds4_back_as_touchpad_click: true,
            motion_as_ds4: true,
            touchpad_as_ds4: true,
            always_send_scancodes: true,
            native_pen_touch: true,
            controller: true,
        }
    }
}

pub fn platform_caps(config: &WinInputConfig, synthetic_pointer: bool) -> PlatformCaps {
    let mut caps = 0;
    if config.controller && config.gamepad != GamepadChoice::X360 {
        caps |= PlatformCaps::CONTROLLER_TOUCH;
    }
    if config.native_pen_touch && synthetic_pointer {
        caps |= PlatformCaps::PEN_TOUCH;
    }
    PlatformCaps(caps)
}

pub struct WinInput {
    config: WinInputConfig,
    mouse: MouseGeometry,
    touchscreen: Option<Touchscreen>,
    pen_tablet: Option<PenTablet>,
    gamepads: GamepadBus,
}

impl WinInput {
    pub fn new(config: WinInputConfig) -> Self {
        ensure_per_monitor_dpi_awareness();
        if config.controller {
            GamepadBus::probe();
        }
        let rules = SelectionRules {
            choice: config.gamepad,
            motion_as_ds4: config.motion_as_ds4,
            touchpad_as_ds4: config.touchpad_as_ds4,
        };
        let (touchscreen, pen_tablet) = if synthetic_pointer_available() {
            (
                Touchscreen::create()
                    .map_err(|error| {
                        tracing::warn!("create Windows touchscreen device: {}", error);
                    })
                    .ok(),
                PenTablet::create()
                    .map_err(|error| {
                        tracing::warn!("create Windows pen tablet device: {}", error);
                    })
                    .ok(),
            )
        } else {
            (None, None)
        };
        Self {
            config,
            mouse: MouseGeometry::default(),
            touchscreen,
            pen_tablet,
            gamepads: GamepadBus::new(rules, config.ds4_back_as_touchpad_click),
        }
    }

    pub fn config(&self) -> &WinInputConfig {
        &self.config
    }
}

const MOUSE_OPERATION: &str = "submit Windows mouse input";

impl InputPlatform for WinInput {
    fn mouse_location(&mut self) -> Option<(i32, i32)> {
        cursor_position()
    }

    fn move_mouse(&mut self, delta_x: i32, delta_y: i32) {
        send_inputs(&[relative_move_input(delta_x, delta_y)], MOUSE_OPERATION);
    }

    fn move_mouse_in_port(&mut self, touch_port: &TouchPort, delta_x: i32, delta_y: i32) {
        self.mouse.update(touch_port);
        send_inputs(&[relative_move_input(delta_x, delta_y)], MOUSE_OPERATION);
    }

    fn abs_mouse(&mut self, touch_port: &TouchPort, x: f32, y: f32) {
        self.mouse.update(touch_port);
        let (axis_x, axis_y) = self.mouse.absolute_axes(x, y);
        send_inputs(&[absolute_move_input(axis_x, axis_y)], MOUSE_OPERATION);
    }

    fn button_mouse(&mut self, button: i32, release: bool) {
        match button_input(button, release) {
            Some(input) => send_inputs(&[input], MOUSE_OPERATION),
            None => tracing::warn!("Unknown mouse button: {}", button),
        }
    }

    fn scroll(&mut self, distance: i32) {
        send_inputs(&[vertical_scroll_input(distance)], MOUSE_OPERATION);
    }

    fn hscroll(&mut self, distance: i32) {
        send_inputs(&[horizontal_scroll_input(distance)], MOUSE_OPERATION);
    }

    fn keyboard_update(&mut self, modcode: u16, release: bool, flags: u8, extended: bool) {
        if modcode == ime_mode::VK_IME_OFF {
            if !release {
                let mut focus = FocusInputMethod::new(self.config.always_send_scancodes);
                let class = focus.class();
                match ime_mode::switch_to_latin(&mut focus) {
                    LatinSwitch::Switched { from, polls } => tracing::info!(
                        "IME off key: Han/Eng sent, {class} types Latin letters after {polls} poll(s) (was {from:?})"
                    ),
                    LatinSwitch::AlreadyLatin { mode } => {
                        tracing::info!(
                            "IME off key: {class} already types Latin letters ({mode:?})"
                        )
                    }
                    LatinSwitch::StillNative { from } => tracing::warn!(
                        "IME off key: Han/Eng sent but {class} still reports Hangul ({from:?})"
                    ),
                    LatinSwitch::NotFollowed { from } => tracing::warn!(
                        "IME off key: {class} did not report the Han/Eng key ({from:?}); sent it again to undo it"
                    ),
                    LatinSwitch::Unreadable { mode } => {
                        tracing::warn!(
                            "IME off key: {class} reports no usable mode ({mode:?}); nothing sent"
                        )
                    }
                    LatinSwitch::Failed(failure) => {
                        tracing::warn!(
                            "IME off key: {class} has no readable input method ({failure:?}); nothing sent"
                        )
                    }
                }
            }
            return;
        }
        let event = KeyboardEvent::from_platform(
            modcode,
            release,
            flags,
            extended,
            self.config.always_send_scancodes,
        );
        send_inputs(
            &[keyboard_input(&event, &WIN32_KEY_LOOKUP)],
            "submit Windows keyboard input",
        );
    }

    fn unicode(&mut self, utf8: &[u8]) {
        if utf8.is_empty() {
            return;
        }
        match std::str::from_utf8(utf8) {
            Ok(text) => send_inputs(&text_inputs(text), "submit Windows keyboard text input"),
            Err(error) => {
                tracing::warn!("convert UTF-8 text for Windows keyboard input: {}", error)
            }
        }
    }

    fn touch_update(&mut self, touch_port: &TouchPort, touch: &TouchInput) {
        if let Some(touchscreen) = self.touchscreen.as_mut() {
            touchscreen.update(touch_port, touch);
        }
    }

    fn pen_update(&mut self, touch_port: &TouchPort, pen: &PenInput) {
        if let Some(pen_tablet) = self.pen_tablet.as_mut() {
            pen_tablet.update(touch_port, pen);
        }
    }

    fn alloc_gamepad(
        &mut self,
        id: GamepadId,
        arrival: &GamepadArrival,
        feedback: FeedbackSender,
    ) -> Result<(), String> {
        self.gamepads.alloc(id, arrival, feedback)
    }

    fn rebind_gamepad(&mut self, id: GamepadId, feedback: FeedbackSender) -> Result<(), String> {
        self.gamepads.rebind(id, feedback)
    }

    fn free_gamepad(&mut self, global_index: i32) {
        self.gamepads.free(global_index);
    }

    fn gamepad_update(&mut self, global_index: i32, state: &GamepadState) {
        self.gamepads.update(global_index, state);
    }

    fn gamepad_touch(&mut self, touch: &GamepadTouch) {
        self.gamepads.touch(touch);
    }

    fn gamepad_motion(&mut self, motion: &GamepadMotion) {
        self.gamepads.motion(motion);
    }

    fn gamepad_battery(&mut self, battery: &GamepadBattery) {
        self.gamepads.battery(battery);
    }

    fn capabilities(&self) -> PlatformCaps {
        platform_caps(&self.config, synthetic_pointer_available())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_sunshine_input_defaults() {
        let config = WinInputConfig::default();
        assert_eq!(config.gamepad, GamepadChoice::Auto);
        assert!(config.ds4_back_as_touchpad_click);
        assert!(config.motion_as_ds4);
        assert!(config.touchpad_as_ds4);
        assert!(config.always_send_scancodes);
        assert!(config.native_pen_touch);
        assert!(config.controller);
    }

    #[test]
    fn default_capabilities_advertise_pen_touch_and_controller_extensions() {
        let caps = platform_caps(&WinInputConfig::default(), true);
        assert_eq!(
            caps.0,
            PlatformCaps::PEN_TOUCH | PlatformCaps::CONTROLLER_TOUCH
        );
    }

    #[test]
    fn x360_only_setups_do_not_advertise_controller_touch() {
        let config = WinInputConfig {
            gamepad: GamepadChoice::X360,
            ..WinInputConfig::default()
        };
        assert_eq!(platform_caps(&config, true).0, PlatformCaps::PEN_TOUCH);
        let ds4 = WinInputConfig {
            gamepad: GamepadChoice::Ds4,
            ..WinInputConfig::default()
        };
        assert_eq!(
            platform_caps(&ds4, true).0,
            PlatformCaps::PEN_TOUCH | PlatformCaps::CONTROLLER_TOUCH
        );
    }

    #[test]
    fn disabled_features_are_not_advertised() {
        let config = WinInputConfig {
            controller: false,
            native_pen_touch: false,
            ..WinInputConfig::default()
        };
        assert_eq!(platform_caps(&config, true).0, 0);
    }

    #[test]
    fn pen_touch_needs_the_synthetic_pointer_api() {
        assert_eq!(
            platform_caps(&WinInputConfig::default(), false).0,
            PlatformCaps::CONTROLLER_TOUCH
        );
    }

    #[test]
    fn win_input_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<WinInput>();
    }
}
