use meta_deck_platform::GamepadArrival;

use crate::moonlight::{
    LI_CCAP_ACCEL, LI_CCAP_GYRO, LI_CCAP_RGB_LED, LI_CCAP_TOUCHPAD, LI_CTYPE_PS, LI_CTYPE_XBOX,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GamepadChoice {
    #[default]
    Auto,
    X360,
    Ds4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GamepadKind {
    X360,
    Ds4,
}

impl GamepadKind {
    pub fn display_name(self) -> &'static str {
        match self {
            GamepadKind::X360 => "Xbox 360",
            GamepadKind::Ds4 => "DualShock 4",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionReason {
    ManualSelection,
    ClientReportedType,
    MotionSensorPresence,
    TouchpadPresence,
    Default,
}

impl SelectionReason {
    pub fn description(self) -> &'static str {
        match self {
            SelectionReason::ManualSelection => "manual selection",
            SelectionReason::ClientReportedType => "auto-selected by client-reported type",
            SelectionReason::MotionSensorPresence => "auto-selected by motion sensor presence",
            SelectionReason::TouchpadPresence => "auto-selected by touchpad presence",
            SelectionReason::Default => "default",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionRules {
    pub choice: GamepadChoice,
    pub motion_as_ds4: bool,
    pub touchpad_as_ds4: bool,
}

impl Default for SelectionRules {
    fn default() -> Self {
        Self {
            choice: GamepadChoice::Auto,
            motion_as_ds4: true,
            touchpad_as_ds4: true,
        }
    }
}

pub fn select_gamepad(
    rules: &SelectionRules,
    arrival: &GamepadArrival,
) -> (GamepadKind, SelectionReason) {
    match rules.choice {
        GamepadChoice::X360 => return (GamepadKind::X360, SelectionReason::ManualSelection),
        GamepadChoice::Ds4 => return (GamepadKind::Ds4, SelectionReason::ManualSelection),
        GamepadChoice::Auto => {}
    }
    if arrival.kind == LI_CTYPE_PS {
        return (GamepadKind::Ds4, SelectionReason::ClientReportedType);
    }
    if arrival.kind == LI_CTYPE_XBOX {
        return (GamepadKind::X360, SelectionReason::ClientReportedType);
    }
    if rules.motion_as_ds4 && arrival.capabilities & (LI_CCAP_ACCEL | LI_CCAP_GYRO) != 0 {
        return (GamepadKind::Ds4, SelectionReason::MotionSensorPresence);
    }
    if rules.touchpad_as_ds4 && arrival.capabilities & LI_CCAP_TOUCHPAD != 0 {
        return (GamepadKind::Ds4, SelectionReason::TouchpadPresence);
    }
    (GamepadKind::X360, SelectionReason::Default)
}

pub fn selection_message(global_index: i32, kind: GamepadKind, reason: SelectionReason) -> String {
    format!(
        "Gamepad {} will be {} controller ({})",
        global_index,
        kind.display_name(),
        reason.description()
    )
}

pub fn capability_warnings(global_index: i32, kind: GamepadKind, capabilities: u16) -> Vec<String> {
    let mut warnings = Vec::new();
    match kind {
        GamepadKind::X360 => {
            if capabilities & (LI_CCAP_ACCEL | LI_CCAP_GYRO) != 0 {
                warnings.push(format!(
                    "Gamepad {global_index} has motion sensors, but they are not usable when emulating an Xbox 360 controller"
                ));
            }
            if capabilities & LI_CCAP_TOUCHPAD != 0 {
                warnings.push(format!(
                    "Gamepad {global_index} has a touchpad, but it is not usable when emulating an Xbox 360 controller"
                ));
            }
            if capabilities & LI_CCAP_RGB_LED != 0 {
                warnings.push(format!(
                    "Gamepad {global_index} has an RGB LED, but it is not usable when emulating an Xbox 360 controller"
                ));
            }
        }
        GamepadKind::Ds4 => {
            if capabilities & (LI_CCAP_ACCEL | LI_CCAP_GYRO) == 0 {
                warnings.push(format!(
                    "Gamepad {global_index} is emulating a DualShock 4 controller, but the client gamepad doesn't have motion sensors active"
                ));
            }
            if capabilities & LI_CCAP_TOUCHPAD == 0 {
                warnings.push(format!(
                    "Gamepad {global_index} is emulating a DualShock 4 controller, but the client gamepad doesn't have a touchpad"
                ));
            }
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moonlight::{LI_CCAP_RUMBLE, LI_CTYPE_NINTENDO, LI_CTYPE_UNKNOWN};

    fn arrival(kind: u8, capabilities: u16) -> GamepadArrival {
        GamepadArrival {
            kind,
            capabilities,
            supported_buttons: 0,
        }
    }

    fn rules(choice: GamepadChoice) -> SelectionRules {
        SelectionRules {
            choice,
            ..SelectionRules::default()
        }
    }

    #[test]
    fn manual_choice_overrides_everything() {
        let ps_with_everything = arrival(LI_CTYPE_PS, LI_CCAP_ACCEL | LI_CCAP_TOUCHPAD);
        assert_eq!(
            select_gamepad(&rules(GamepadChoice::X360), &ps_with_everything),
            (GamepadKind::X360, SelectionReason::ManualSelection)
        );
        let xbox = arrival(LI_CTYPE_XBOX, 0);
        assert_eq!(
            select_gamepad(&rules(GamepadChoice::Ds4), &xbox),
            (GamepadKind::Ds4, SelectionReason::ManualSelection)
        );
    }

    #[test]
    fn client_reported_type_wins_in_auto_mode() {
        let auto = rules(GamepadChoice::Auto);
        assert_eq!(
            select_gamepad(&auto, &arrival(LI_CTYPE_PS, 0)),
            (GamepadKind::Ds4, SelectionReason::ClientReportedType)
        );
        assert_eq!(
            select_gamepad(
                &auto,
                &arrival(LI_CTYPE_XBOX, LI_CCAP_ACCEL | LI_CCAP_TOUCHPAD)
            ),
            (GamepadKind::X360, SelectionReason::ClientReportedType)
        );
    }

    #[test]
    fn motion_sensors_select_ds4_before_touchpad() {
        let auto = rules(GamepadChoice::Auto);
        assert_eq!(
            select_gamepad(&auto, &arrival(LI_CTYPE_UNKNOWN, LI_CCAP_GYRO)),
            (GamepadKind::Ds4, SelectionReason::MotionSensorPresence)
        );
        assert_eq!(
            select_gamepad(
                &auto,
                &arrival(LI_CTYPE_NINTENDO, LI_CCAP_ACCEL | LI_CCAP_TOUCHPAD)
            ),
            (GamepadKind::Ds4, SelectionReason::MotionSensorPresence)
        );
    }

    #[test]
    fn touchpad_selects_ds4_when_there_is_no_motion() {
        let auto = rules(GamepadChoice::Auto);
        assert_eq!(
            select_gamepad(&auto, &arrival(LI_CTYPE_UNKNOWN, LI_CCAP_TOUCHPAD)),
            (GamepadKind::Ds4, SelectionReason::TouchpadPresence)
        );
    }

    #[test]
    fn motion_and_touchpad_switches_can_be_turned_off() {
        let no_motion = SelectionRules {
            motion_as_ds4: false,
            ..SelectionRules::default()
        };
        assert_eq!(
            select_gamepad(&no_motion, &arrival(LI_CTYPE_UNKNOWN, LI_CCAP_ACCEL)),
            (GamepadKind::X360, SelectionReason::Default)
        );
        let no_touchpad = SelectionRules {
            touchpad_as_ds4: false,
            ..SelectionRules::default()
        };
        assert_eq!(
            select_gamepad(&no_touchpad, &arrival(LI_CTYPE_UNKNOWN, LI_CCAP_TOUCHPAD)),
            (GamepadKind::X360, SelectionReason::Default)
        );
        let neither = SelectionRules {
            choice: GamepadChoice::Auto,
            motion_as_ds4: false,
            touchpad_as_ds4: false,
        };
        assert_eq!(
            select_gamepad(
                &neither,
                &arrival(LI_CTYPE_UNKNOWN, LI_CCAP_ACCEL | LI_CCAP_TOUCHPAD)
            ),
            (GamepadKind::X360, SelectionReason::Default)
        );
    }

    #[test]
    fn plain_controllers_default_to_x360() {
        let auto = rules(GamepadChoice::Auto);
        assert_eq!(
            select_gamepad(&auto, &arrival(LI_CTYPE_UNKNOWN, LI_CCAP_RUMBLE)),
            (GamepadKind::X360, SelectionReason::Default)
        );
        assert_eq!(
            select_gamepad(&auto, &arrival(LI_CTYPE_NINTENDO, 0)),
            (GamepadKind::X360, SelectionReason::Default)
        );
    }

    #[test]
    fn default_rules_follow_sunshine_defaults() {
        let defaults = SelectionRules::default();
        assert_eq!(defaults.choice, GamepadChoice::Auto);
        assert!(defaults.motion_as_ds4);
        assert!(defaults.touchpad_as_ds4);
    }

    #[test]
    fn selection_messages_match_sunshine_log_lines() {
        assert_eq!(
            selection_message(3, GamepadKind::X360, SelectionReason::ManualSelection),
            "Gamepad 3 will be Xbox 360 controller (manual selection)"
        );
        assert_eq!(
            selection_message(0, GamepadKind::Ds4, SelectionReason::ClientReportedType),
            "Gamepad 0 will be DualShock 4 controller (auto-selected by client-reported type)"
        );
        assert_eq!(
            selection_message(1, GamepadKind::Ds4, SelectionReason::MotionSensorPresence),
            "Gamepad 1 will be DualShock 4 controller (auto-selected by motion sensor presence)"
        );
        assert_eq!(
            selection_message(2, GamepadKind::Ds4, SelectionReason::TouchpadPresence),
            "Gamepad 2 will be DualShock 4 controller (auto-selected by touchpad presence)"
        );
        assert_eq!(
            selection_message(2, GamepadKind::X360, SelectionReason::Default),
            "Gamepad 2 will be Xbox 360 controller (default)"
        );
    }

    #[test]
    fn x360_warns_about_unusable_client_features() {
        let warnings = capability_warnings(
            4,
            GamepadKind::X360,
            LI_CCAP_ACCEL | LI_CCAP_TOUCHPAD | LI_CCAP_RGB_LED,
        );
        assert_eq!(warnings.len(), 3);
        assert!(warnings[0].contains("motion sensors"));
        assert!(warnings[1].contains("touchpad"));
        assert!(warnings[2].contains("RGB LED"));
        assert!(capability_warnings(4, GamepadKind::X360, LI_CCAP_RUMBLE).is_empty());
    }

    #[test]
    fn ds4_warns_about_missing_client_features() {
        let warnings = capability_warnings(0, GamepadKind::Ds4, 0);
        assert_eq!(warnings.len(), 2);
        assert!(warnings[0].contains("motion sensors"));
        assert!(warnings[1].contains("touchpad"));
        assert!(
            capability_warnings(0, GamepadKind::Ds4, LI_CCAP_GYRO | LI_CCAP_TOUCHPAD).is_empty()
        );
        assert_eq!(
            capability_warnings(0, GamepadKind::Ds4, LI_CCAP_TOUCHPAD).len(),
            1
        );
    }
}
