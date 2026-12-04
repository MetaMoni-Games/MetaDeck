use std::collections::HashMap;
use std::time::Duration;

pub const KEY_REPEAT_FREQUENCY_DEFAULT: f64 = 24.9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GamepadDriver {
    #[default]
    Unset,
    All,
    VirtualHid,
    ViGEmBus,
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InputConfig {
    pub keybindings: HashMap<i32, i32>,
    pub back_button_timeout: Option<Duration>,
    pub key_repeat_delay: Duration,
    pub key_repeat_period: Duration,
    pub gamepad_driver: GamepadDriver,
    pub keyboard: bool,
    pub key_rightalt_to_key_win: bool,
    pub mouse: bool,
    pub controller: bool,
    pub high_resolution_scrolling: bool,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            keybindings: HashMap::from([(0x10, 0xA0), (0x11, 0xA2), (0x12, 0xA4)]),
            back_button_timeout: None,
            key_repeat_delay: Duration::from_millis(500),
            key_repeat_period: Duration::from_secs_f64(1.0 / KEY_REPEAT_FREQUENCY_DEFAULT),
            gamepad_driver: GamepadDriver::Unset,
            keyboard: true,
            key_rightalt_to_key_win: false,
            mouse: true,
            controller: true,
            high_resolution_scrolling: true,
        }
    }
}

impl InputConfig {
    pub fn enable_rightalt_to_key_win(&mut self) {
        self.key_rightalt_to_key_win = true;
        self.keybindings.entry(0xA5).or_insert(0x5B);
    }

    pub fn map_keycode(&self, key_code: i16) -> i16 {
        match self.keybindings.get(&i32::from(key_code)) {
            Some(mapped) => *mapped as i16,
            None => key_code,
        }
    }

    pub fn gamepads_enabled(&self) -> bool {
        self.controller && self.gamepad_driver != GamepadDriver::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_sunshine_config() {
        let config = InputConfig::default();
        assert_eq!(config.keybindings.len(), 3);
        assert_eq!(config.keybindings[&0x10], 0xA0);
        assert_eq!(config.keybindings[&0x11], 0xA2);
        assert_eq!(config.keybindings[&0x12], 0xA4);
        assert_eq!(config.back_button_timeout, None);
        assert_eq!(config.key_repeat_delay, Duration::from_millis(500));
        assert!((config.key_repeat_period.as_secs_f64() - 1.0 / 24.9).abs() < 1e-9);
        assert!(config.keyboard && config.mouse && config.controller);
        assert!(!config.key_rightalt_to_key_win);
        assert!(config.high_resolution_scrolling);
        assert_eq!(config.gamepad_driver, GamepadDriver::Unset);
        assert!(config.gamepads_enabled());
    }

    #[test]
    fn rightalt_binding_does_not_override_an_existing_entry() {
        let mut config = InputConfig::default();
        config.enable_rightalt_to_key_win();
        assert!(config.key_rightalt_to_key_win);
        assert_eq!(config.keybindings[&0xA5], 0x5B);

        let mut custom = InputConfig::default();
        custom.keybindings.insert(0xA5, 0x20);
        custom.enable_rightalt_to_key_win();
        assert_eq!(custom.keybindings[&0xA5], 0x20);
    }

    #[test]
    fn keycodes_are_remapped_through_the_bindings() {
        let config = InputConfig::default();
        assert_eq!(config.map_keycode(0x10), 0xA0);
        assert_eq!(config.map_keycode(0x41), 0x41);
    }

    #[test]
    fn gamepads_are_disabled_by_the_none_driver_or_controller_flag() {
        let mut config = InputConfig {
            gamepad_driver: GamepadDriver::None,
            ..InputConfig::default()
        };
        assert!(!config.gamepads_enabled());
        config.gamepad_driver = GamepadDriver::ViGEmBus;
        assert!(config.gamepads_enabled());
        config.controller = false;
        assert!(!config.gamepads_enabled());
    }
}
