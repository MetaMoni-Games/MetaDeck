use meta_deck_platform::TouchPort;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{XBUTTON1, XBUTTON2};

use crate::display_geometry::{self, Viewport};
use crate::moonlight::{BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT, BUTTON_X1, BUTTON_X2};

const ABSOLUTE_AXIS_MAX: f32 = u16::MAX as f32;

fn mouse_input(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, mouse_data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

pub fn scale_absolute_axis(value: f32, dimension: i32) -> i32 {
    if dimension <= 1 {
        return 0;
    }
    let clamped = value.clamp(0.0, dimension as f32);
    let scaled = clamped * ABSOLUTE_AXIS_MAX / dimension as f32;
    scaled.round() as i32
}

pub fn scale_absolute_axis_to_viewport(
    value: f32,
    source_dimension: i32,
    viewport_offset: i32,
    viewport_dimension: i32,
    desktop_offset: i32,
    desktop_dimension: i32,
) -> i32 {
    if source_dimension <= 0 || viewport_dimension <= 0 || desktop_dimension <= 0 {
        return 0;
    }
    let clamped = value.clamp(0.0, source_dimension as f32);
    let viewport_span = (viewport_dimension - 1).max(0) as f32;
    let target = (viewport_offset - desktop_offset) as f32
        + clamped * viewport_span / source_dimension as f32;
    scale_absolute_axis(target, desktop_dimension)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MouseGeometry {
    desktop: Viewport,
    viewport: Viewport,
}

impl MouseGeometry {
    pub fn desktop(&self) -> Viewport {
        self.desktop
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    pub fn update(&mut self, touch_port: &TouchPort) {
        let (desktop, viewport) = display_geometry::pointer_viewports(touch_port);
        if self.desktop == desktop && self.viewport == viewport {
            return;
        }
        self.desktop = desktop;
        self.viewport = viewport;
    }

    pub fn absolute_axes(&self, x: f32, y: f32) -> (i32, i32) {
        let local_x = x - self.viewport.offset_x as f32;
        let local_y = y - self.viewport.offset_y as f32;
        if self.viewport.has_area() {
            (
                scale_absolute_axis_to_viewport(
                    local_x,
                    self.viewport.width,
                    self.viewport.offset_x,
                    self.viewport.width,
                    self.desktop.offset_x,
                    self.desktop.width,
                ),
                scale_absolute_axis_to_viewport(
                    local_y,
                    self.viewport.height,
                    self.viewport.offset_y,
                    self.viewport.height,
                    self.desktop.offset_y,
                    self.desktop.height,
                ),
            )
        } else {
            (
                scale_absolute_axis(local_x, self.viewport.width),
                scale_absolute_axis(local_y, self.viewport.height),
            )
        }
    }
}

pub fn relative_move_input(delta_x: i32, delta_y: i32) -> INPUT {
    mouse_input(MOUSEEVENTF_MOVE, delta_x, delta_y, 0)
}

pub fn absolute_move_input(axis_x: i32, axis_y: i32) -> INPUT {
    mouse_input(
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        axis_x,
        axis_y,
        0,
    )
}

pub fn button_input(button: i32, release: bool) -> Option<INPUT> {
    let pressed = !release;
    let (flags, data) = match button {
        BUTTON_LEFT => (
            if pressed {
                MOUSEEVENTF_LEFTDOWN
            } else {
                MOUSEEVENTF_LEFTUP
            },
            0,
        ),
        BUTTON_MIDDLE => (
            if pressed {
                MOUSEEVENTF_MIDDLEDOWN
            } else {
                MOUSEEVENTF_MIDDLEUP
            },
            0,
        ),
        BUTTON_RIGHT => (
            if pressed {
                MOUSEEVENTF_RIGHTDOWN
            } else {
                MOUSEEVENTF_RIGHTUP
            },
            0,
        ),
        BUTTON_X1 => (
            if pressed {
                MOUSEEVENTF_XDOWN
            } else {
                MOUSEEVENTF_XUP
            },
            u32::from(XBUTTON1),
        ),
        BUTTON_X2 => (
            if pressed {
                MOUSEEVENTF_XDOWN
            } else {
                MOUSEEVENTF_XUP
            },
            u32::from(XBUTTON2),
        ),
        _ => return None,
    };
    Some(mouse_input(flags, 0, 0, data))
}

pub fn vertical_scroll_input(high_res_distance: i32) -> INPUT {
    mouse_input(MOUSEEVENTF_WHEEL, 0, 0, high_res_distance as u32)
}

pub fn horizontal_scroll_input(high_res_distance: i32) -> INPUT {
    mouse_input(MOUSEEVENTF_HWHEEL, 0, 0, high_res_distance as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(input: &INPUT) -> MOUSEINPUT {
        assert_eq!(input.r#type, INPUT_MOUSE);
        unsafe { input.Anonymous.mi }
    }

    fn port(offset_x: i32, width: i32, logical_width: i32) -> TouchPort {
        TouchPort {
            offset_x,
            offset_y: 0,
            width,
            height: 1080,
            logical_width,
            logical_height: if logical_width > 0 { 1080 } else { 0 },
            env_offset_x: 0,
            env_offset_y: 0,
        }
    }

    #[test]
    fn relative_move_carries_deltas() {
        let input = mouse(&relative_move_input(-7, 12));
        assert_eq!((input.dx, input.dy), (-7, 12));
        assert_eq!(input.dwFlags, MOUSEEVENTF_MOVE);
        assert_eq!(input.mouseData, 0);
    }

    #[test]
    fn absolute_move_spans_the_virtual_desktop() {
        let input = mouse(&absolute_move_input(32768, 100));
        assert_eq!((input.dx, input.dy), (32768, 100));
        assert!(input.dwFlags.contains(MOUSEEVENTF_MOVE));
        assert!(input.dwFlags.contains(MOUSEEVENTF_ABSOLUTE));
        assert!(input.dwFlags.contains(MOUSEEVENTF_VIRTUALDESK));
    }

    #[test]
    fn scale_absolute_axis_maps_to_the_sixteen_bit_range() {
        assert_eq!(scale_absolute_axis(0.0, 1920), 0);
        assert_eq!(scale_absolute_axis(1920.0, 1920), 65535);
        assert_eq!(scale_absolute_axis(960.0, 1920), 32768);
        assert_eq!(scale_absolute_axis(-5.0, 1920), 0);
        assert_eq!(scale_absolute_axis(5000.0, 1920), 65535);
        assert_eq!(scale_absolute_axis(1.0, 3840), 17);
    }

    #[test]
    fn scale_absolute_axis_rejects_degenerate_dimensions() {
        assert_eq!(scale_absolute_axis(10.0, 1), 0);
        assert_eq!(scale_absolute_axis(10.0, 0), 0);
        assert_eq!(scale_absolute_axis(10.0, -4), 0);
    }

    #[test]
    fn viewport_scaling_places_the_viewport_inside_the_desktop() {
        assert_eq!(
            scale_absolute_axis_to_viewport(0.0, 1920, 1920, 1920, 0, 3840),
            32768
        );
        assert_eq!(
            scale_absolute_axis_to_viewport(1920.0, 1920, 1920, 1920, 0, 3840),
            65518
        );
        assert_eq!(
            scale_absolute_axis_to_viewport(960.0, 1920, 0, 1920, 0, 3840),
            16375
        );
        assert_eq!(
            scale_absolute_axis_to_viewport(5000.0, 1920, 0, 1920, 0, 1920),
            65501
        );
        assert_eq!(
            scale_absolute_axis_to_viewport(10.0, 0, 0, 1920, 0, 1920),
            0
        );
        assert_eq!(
            scale_absolute_axis_to_viewport(10.0, 1920, 0, 0, 0, 1920),
            0
        );
        assert_eq!(
            scale_absolute_axis_to_viewport(10.0, 1920, 0, 1920, 0, 0),
            0
        );
    }

    #[test]
    fn negative_desktop_origin_shifts_the_target() {
        assert_eq!(
            scale_absolute_axis_to_viewport(0.0, 1920, 0, 1920, -1920, 3840),
            32768
        );
    }

    #[test]
    fn geometry_starts_empty_and_follows_the_touch_port() {
        let mut geometry = MouseGeometry::default();
        assert!(!geometry.viewport().has_area());
        geometry.update(&port(1920, 3840, 1920));
        assert_eq!(geometry.viewport().offset_x, 1920);
        assert_eq!(geometry.desktop().width, 3840);
        let before = geometry;
        geometry.update(&port(1920, 3840, 1920));
        assert_eq!(geometry, before);
    }

    #[test]
    fn absolute_axes_subtract_the_viewport_offset_before_scaling() {
        let mut geometry = MouseGeometry::default();
        geometry.update(&port(1920, 3840, 1920));
        assert_eq!(geometry.absolute_axes(1920.0, 540.0), (32768, 32737));
        assert_eq!(geometry.absolute_axes(3840.0, 1080.0), (65518, 65474));
    }

    #[test]
    fn absolute_axes_before_any_viewport_use_the_plain_scale() {
        let geometry = MouseGeometry::default();
        assert_eq!(geometry.absolute_axes(10.0, 10.0), (0, 0));
    }

    #[test]
    fn single_display_absolute_axes() {
        let mut geometry = MouseGeometry::default();
        geometry.update(&port(0, 1920, 1920));
        assert_eq!(geometry.absolute_axes(0.0, 0.0), (0, 0));
        assert_eq!(geometry.absolute_axes(1920.0, 1080.0), (65501, 65474));
        assert_eq!(geometry.absolute_axes(960.0, 540.0), (32750, 32737));
    }

    #[test]
    fn buttons_map_to_down_and_up_flags() {
        let cases = [
            (BUTTON_LEFT, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
            (
                BUTTON_MIDDLE,
                MOUSEEVENTF_MIDDLEDOWN,
                MOUSEEVENTF_MIDDLEUP,
                0,
            ),
            (BUTTON_RIGHT, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
            (BUTTON_X1, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
            (BUTTON_X2, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
        ];
        for (button, down, up, data) in cases {
            let pressed = mouse(&button_input(button, false).expect("known button"));
            assert_eq!(pressed.dwFlags, down, "button {button} down");
            assert_eq!(pressed.mouseData, data);
            let released = mouse(&button_input(button, true).expect("known button"));
            assert_eq!(released.dwFlags, up, "button {button} up");
            assert_eq!(released.mouseData, data);
        }
    }

    #[test]
    fn unknown_buttons_are_ignored() {
        assert!(button_input(0, false).is_none());
        assert!(button_input(6, true).is_none());
        assert!(button_input(-1, false).is_none());
    }

    #[test]
    fn scroll_distance_is_passed_in_wheel_units() {
        let up = mouse(&vertical_scroll_input(120));
        assert_eq!(up.dwFlags, MOUSEEVENTF_WHEEL);
        assert_eq!(up.mouseData as i32, 120);
        assert_eq!(mouse(&vertical_scroll_input(-240)).mouseData as i32, -240);
        let right = mouse(&horizontal_scroll_input(-120));
        assert_eq!(right.dwFlags, MOUSEEVENTF_HWHEEL);
        assert_eq!(right.mouseData as i32, -120);
    }
}
