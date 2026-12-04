use std::time::{Duration, Instant};

use meta_deck_platform::InputPlatform;
use tracing::warn;

use crate::input::config::InputConfig;
use crate::input::packet::{BUTTON_LEFT, BUTTON_RIGHT};
use crate::input::touch_port::StreamTouchPort;

const WHEEL_DELTA: i32 = 120;
const TRACKED_BUTTONS: usize = 5;
const LEFT_BUTTON_RELEASE_DELAY: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LeftButtonDelay {
    #[default]
    Enabled,
    Disabled,
    Pending,
}

#[derive(Debug, Default)]
pub struct MouseState {
    press: [bool; TRACKED_BUTTONS],
}

#[derive(Debug, Default)]
pub struct ClientMouse {
    left_delay: LeftButtonDelay,
    left_release_due: Option<Instant>,
    accumulated_vscroll_delta: i32,
    accumulated_hscroll_delta: i32,
}

impl ClientMouse {
    pub fn relative_move(
        &mut self,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        touch_port: &StreamTouchPort,
        delta_x: i16,
        delta_y: i16,
    ) {
        if !config.mouse {
            return;
        }

        self.left_delay = LeftButtonDelay::Disabled;
        if touch_port.is_initialized() {
            platform.move_mouse_in_port(
                &touch_port.platform_port(),
                i32::from(delta_x),
                i32::from(delta_y),
            );
        } else {
            platform.move_mouse(i32::from(delta_x), i32::from(delta_y));
        }
    }

    pub fn absolute_move(
        &mut self,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        touch_port: &StreamTouchPort,
        position: (i16, i16),
        size: (i16, i16),
    ) {
        if !config.mouse {
            return;
        }

        if self.left_delay == LeftButtonDelay::Disabled {
            self.left_delay = LeftButtonDelay::Enabled;
        }

        if size.0 == 0 || size.1 == 0 {
            warn!("Moonlight passed invalid dimensions");
            return;
        }

        let Some(coordinates) = touch_port.client_to_touchport(
            (f32::from(position.0), f32::from(position.1)),
            (f32::from(size.0), f32::from(size.1)),
        ) else {
            return;
        };

        platform.abs_mouse(&touch_port.platform_port(), coordinates.0, coordinates.1);
    }

    pub fn scroll(&mut self, platform: &mut dyn InputPlatform, config: &InputConfig, amount: i16) {
        if !config.mouse {
            return;
        }

        if config.high_resolution_scrolling {
            platform.scroll(i32::from(amount));
        } else {
            self.accumulated_vscroll_delta += i32::from(amount);
            let full_ticks = self.accumulated_vscroll_delta / WHEEL_DELTA;
            if full_ticks != 0 {
                platform.scroll(full_ticks * WHEEL_DELTA);
                self.accumulated_vscroll_delta -= full_ticks * WHEEL_DELTA;
            }
        }
    }

    pub fn horizontal_scroll(
        &mut self,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        amount: i16,
    ) {
        if !config.mouse {
            return;
        }

        if config.high_resolution_scrolling {
            platform.hscroll(i32::from(amount));
        } else {
            self.accumulated_hscroll_delta += i32::from(amount);
            let full_ticks = self.accumulated_hscroll_delta / WHEEL_DELTA;
            if full_ticks != 0 {
                platform.hscroll(full_ticks * WHEEL_DELTA);
                self.accumulated_hscroll_delta -= full_ticks * WHEEL_DELTA;
            }
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.left_release_due
    }

    pub fn cancel_pending_release(&mut self) {
        self.left_release_due = None;
    }
}

impl MouseState {
    pub fn button(
        &mut self,
        client: &mut ClientMouse,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        button: u8,
        release: bool,
        now: Instant,
    ) {
        if !config.mouse {
            return;
        }

        let index = usize::from(button);
        if button > 0 && index < TRACKED_BUTTONS {
            if self.press[index] != release {
                return;
            }
            self.press[index] = !release;
        }

        if button == BUTTON_LEFT && release && client.left_delay == LeftButtonDelay::Enabled {
            client.left_release_due = Some(now + LEFT_BUTTON_RELEASE_DELAY);
            client.left_delay = LeftButtonDelay::Pending;
            return;
        }

        if button == BUTTON_RIGHT && !release && client.left_delay == LeftButtonDelay::Pending {
            platform.button_mouse(i32::from(BUTTON_RIGHT), false);
            platform.button_mouse(i32::from(BUTTON_RIGHT), true);
            self.press[usize::from(BUTTON_RIGHT)] = false;
            return;
        }

        platform.button_mouse(i32::from(button), release);
    }

    pub fn poll(
        &mut self,
        client: &mut ClientMouse,
        platform: &mut dyn InputPlatform,
        now: Instant,
    ) {
        let Some(due) = client.left_release_due else {
            return;
        };
        if due > now {
            return;
        }
        client.left_release_due = None;

        if self.press[usize::from(BUTTON_LEFT)] {
            return;
        }
        platform.button_mouse(i32::from(BUTTON_LEFT), true);
        self.press[usize::from(BUTTON_LEFT)] = false;
        client.left_delay = LeftButtonDelay::Enabled;
    }

    pub fn release_all(&mut self, platform: &mut dyn InputPlatform) {
        for (button, pressed) in self.press.iter_mut().enumerate() {
            if *pressed {
                platform.button_mouse(button as i32, true);
                *pressed = false;
            }
        }
    }
}
