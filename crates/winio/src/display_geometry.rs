use meta_deck_platform::TouchPort;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Viewport {
    pub offset_x: i32,
    pub offset_y: i32,
    pub width: i32,
    pub height: i32,
}

impl Viewport {
    pub fn has_area(&self) -> bool {
        self.width > 0 && self.height > 0
    }
}

pub fn pointer_viewports(touch_port: &TouchPort) -> (Viewport, Viewport) {
    let desktop = Viewport {
        offset_x: touch_port.env_offset_x,
        offset_y: touch_port.env_offset_y,
        width: touch_port.width,
        height: touch_port.height,
    };
    if touch_port.logical_width <= 0 || touch_port.logical_height <= 0 {
        return (desktop, desktop);
    }
    (
        desktop,
        Viewport {
            offset_x: touch_port.offset_x,
            offset_y: touch_port.offset_y,
            width: touch_port.logical_width,
            height: touch_port.logical_height,
        },
    )
}

pub fn pointer_viewport(touch_port: &TouchPort) -> Viewport {
    Viewport {
        offset_x: touch_port.offset_x,
        offset_y: touch_port.offset_y,
        width: touch_port.width,
        height: touch_port.height,
    }
}

pub fn virtual_screen_viewport() -> Viewport {
    Viewport {
        offset_x: unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) },
        offset_y: unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) },
        width: unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1),
        height: unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1),
    }
}

pub fn resolve_pointer_viewport_with(viewport: Viewport, fallback: Viewport) -> Viewport {
    if viewport.has_area() {
        viewport
    } else {
        fallback
    }
}

pub fn pointer_location_in(viewport: &Viewport, x: f32, y: f32) -> (i32, i32) {
    (
        viewport.offset_x + (x.clamp(0.0, 1.0) * viewport.width as f32).round() as i32,
        viewport.offset_y + (y.clamp(0.0, 1.0) * viewport.height as f32).round() as i32,
    )
}

pub fn pointer_location(raw_viewport: &Viewport, x: f32, y: f32) -> (i32, i32) {
    let viewport = if raw_viewport.has_area() {
        *raw_viewport
    } else {
        virtual_screen_viewport()
    };
    pointer_location_in(&viewport, x, y)
}

pub fn ensure_per_monitor_dpi_awareness() {
    if let Err(error) =
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
    {
        tracing::debug!("Per-monitor DPI awareness was not changed: {}", error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(width: i32, height: i32) -> TouchPort {
        TouchPort {
            offset_x: 0,
            offset_y: 0,
            width,
            height,
            logical_width: width,
            logical_height: height,
            env_offset_x: 0,
            env_offset_y: 0,
        }
    }

    #[test]
    fn viewports_use_logical_size_for_the_streamed_display() {
        let touch_port = TouchPort {
            offset_x: 1920,
            offset_y: 0,
            width: 3840,
            height: 1080,
            logical_width: 1920,
            logical_height: 1080,
            env_offset_x: -10,
            env_offset_y: -20,
        };
        let (desktop, viewport) = pointer_viewports(&touch_port);
        assert_eq!(
            desktop,
            Viewport {
                offset_x: -10,
                offset_y: -20,
                width: 3840,
                height: 1080
            }
        );
        assert_eq!(
            viewport,
            Viewport {
                offset_x: 1920,
                offset_y: 0,
                width: 1920,
                height: 1080
            }
        );
    }

    #[test]
    fn viewports_fall_back_to_the_desktop_without_logical_size() {
        let mut touch_port = port(3840, 2160);
        touch_port.logical_width = 0;
        touch_port.env_offset_x = -1920;
        let (desktop, viewport) = pointer_viewports(&touch_port);
        assert_eq!(desktop, viewport);
        assert_eq!(desktop.offset_x, -1920);
        touch_port.logical_width = 100;
        touch_port.logical_height = -1;
        let (desktop, viewport) = pointer_viewports(&touch_port);
        assert_eq!(desktop, viewport);
    }

    #[test]
    fn touch_pointer_viewport_uses_the_port_size_and_display_offset() {
        let mut touch_port = port(1280, 720);
        touch_port.offset_x = 100;
        touch_port.offset_y = 50;
        touch_port.logical_width = 5;
        assert_eq!(
            pointer_viewport(&touch_port),
            Viewport {
                offset_x: 100,
                offset_y: 50,
                width: 1280,
                height: 720
            }
        );
    }

    #[test]
    fn pointer_location_rounds_clamps_and_offsets() {
        let viewport = Viewport {
            offset_x: 100,
            offset_y: -50,
            width: 1920,
            height: 1080,
        };
        assert_eq!(pointer_location_in(&viewport, 0.0, 0.0), (100, -50));
        assert_eq!(pointer_location_in(&viewport, 0.5, 0.5), (1060, 490));
        assert_eq!(pointer_location_in(&viewport, 1.0, 1.0), (2020, 1030));
        assert_eq!(pointer_location_in(&viewport, 2.0, -1.0), (2020, -50));
        assert_eq!(pointer_location_in(&viewport, 0.00026, 0.0), (100, -50));
        assert_eq!(pointer_location_in(&viewport, 0.00027, 0.0), (101, -50));
    }

    #[test]
    fn empty_viewport_resolves_to_the_fallback() {
        let fallback = Viewport {
            offset_x: -1,
            offset_y: -2,
            width: 30,
            height: 40,
        };
        assert_eq!(
            resolve_pointer_viewport_with(Viewport::default(), fallback),
            fallback
        );
        let own = Viewport {
            offset_x: 1,
            offset_y: 2,
            width: 3,
            height: 4,
        };
        assert_eq!(resolve_pointer_viewport_with(own, fallback), own);
    }

    #[test]
    fn this_machine_has_a_virtual_screen() {
        let screen = virtual_screen_viewport();
        assert!(screen.has_area());
        let (x, y) = pointer_location(&Viewport::default(), 0.0, 0.0);
        assert_eq!((x, y), (screen.offset_x, screen.offset_y));
    }
}
