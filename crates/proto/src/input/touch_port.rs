use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use meta_deck_platform::TouchPort;
use tracing::{trace, warn};

use crate::input::packet::LI_ROT_UNKNOWN;

const NORMALIZED_RANGE: f32 = 65535.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DisplayGeometry {
    pub width: i32,
    pub height: i32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub logical_width: i32,
    pub logical_height: i32,
    pub env_width: i32,
    pub env_height: i32,
    pub env_offset_x: i32,
    pub env_offset_y: i32,
    pub env_logical_width: i32,
    pub env_logical_height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StreamTouchPort {
    pub port: TouchPort,
    pub env_width: i32,
    pub env_height: i32,
    pub client_offset_x: f32,
    pub client_offset_y: f32,
    pub scalar_inv: f32,
    pub scalar_tpcoords: f32,
    pub env_logical_width: i32,
    pub env_logical_height: i32,
}

impl Default for StreamTouchPort {
    fn default() -> Self {
        Self {
            port: TouchPort::default(),
            env_width: 0,
            env_height: 0,
            client_offset_x: 0.0,
            client_offset_y: 0.0,
            scalar_inv: 1.0,
            scalar_tpcoords: 1.0,
            env_logical_width: 0,
            env_logical_height: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbsolutePointer {
    pub touch_port: TouchPort,
    pub coords: (f32, f32),
    pub rotation: u16,
    pub contact_area: (f32, f32),
}

pub fn clamp(value: f32, low: f32, high: f32) -> f32 {
    if value < low {
        low
    } else if high < value {
        high
    } else {
        value
    }
}

fn multiply_polar_by_cartesian_scalar(radius: f32, angle: f32, scalar: (f32, f32)) -> f32 {
    let mut x = radius * angle.cos();
    let mut y = radius * angle.sin();
    x *= scalar.0;
    y *= scalar.1;
    (f64::from(x).powi(2) + f64::from(y).powi(2)).sqrt() as f32
}

pub fn scale_client_contact_area(
    value: (f32, f32),
    rotation: u16,
    scalar: (f32, f32),
) -> (f32, f32) {
    let angle: f32 = if rotation == LI_ROT_UNKNOWN {
        FRAC_PI_4 as f32
    } else {
        (f64::from(rotation) * (PI / 180.0)) as f32
    };

    let major = value.0;
    let minor = if value.1 != 0.0 { value.1 } else { value.0 };

    (
        multiply_polar_by_cartesian_scalar(major, angle, scalar),
        multiply_polar_by_cartesian_scalar(minor, (f64::from(angle) + FRAC_PI_2) as f32, scalar),
    )
}

impl StreamTouchPort {
    pub fn from_display(display: &DisplayGeometry, stream_width: i32, stream_height: i32) -> Self {
        let display_width = display.width as f32;
        let display_height = display.height as f32;
        let stream_width_f = stream_width as f32;
        let stream_height_f = stream_height as f32;

        let scalar = (stream_width_f / display_width).min(stream_height_f / display_height);

        let mut scalar_tpcoords = 1.0f32;
        let mut env_logical_width = 0;
        let mut env_logical_height = 0;
        if display.logical_width > 0
            && display.logical_height > 0
            && display.env_logical_width > 0
            && display.env_logical_height > 0
        {
            let logical_width = display.logical_width as f32;
            let logical_height = display.logical_height as f32;
            scalar_tpcoords = (display_width / logical_width).min(display_height / logical_height);
            env_logical_width = display.env_logical_width;
            env_logical_height = display.env_logical_height;
        }

        let scaled_width = scalar * display_width;
        let scaled_height = scalar * display_height;

        let client_offset_x = (stream_width_f - scaled_width) * 0.5;
        let client_offset_y = (stream_height_f - scaled_height) * 0.5;

        Self {
            port: TouchPort {
                offset_x: display.offset_x,
                offset_y: display.offset_y,
                width: stream_width,
                height: stream_height,
                logical_width: display.logical_width,
                logical_height: display.logical_height,
                env_offset_x: display.env_offset_x,
                env_offset_y: display.env_offset_y,
            },
            env_width: display.env_width,
            env_height: display.env_height,
            client_offset_x,
            client_offset_y,
            scalar_inv: 1.0 / scalar,
            scalar_tpcoords,
            env_logical_width,
            env_logical_height,
        }
    }

    pub fn is_initialized(&self) -> bool {
        self.port.width != 0 && self.port.height != 0 && self.env_width != 0 && self.env_height != 0
    }

    pub fn platform_port(&self) -> TouchPort {
        let has_logical_environment = self.env_logical_width != 0 && self.env_logical_height != 0;
        TouchPort {
            offset_x: self.port.offset_x,
            offset_y: self.port.offset_y,
            width: if has_logical_environment {
                self.env_logical_width
            } else {
                self.env_width
            },
            height: if has_logical_environment {
                self.env_logical_height
            } else {
                self.env_height
            },
            logical_width: self.port.logical_width,
            logical_height: self.port.logical_height,
            env_offset_x: self.port.env_offset_x,
            env_offset_y: self.port.env_offset_y,
        }
    }

    pub fn client_to_touchport(&self, value: (f32, f32), size: (f32, f32)) -> Option<(f32, f32)> {
        if !self.is_initialized() {
            trace!("Ignoring early absolute input without a touch port");
            return None;
        }

        let scalar_x = self.port.width as f32 / size.0;
        let scalar_y = self.port.height as f32 / size.1;

        let mut x = clamp(value.0, 0.0, size.0) * scalar_x;
        let mut y = clamp(value.1, 0.0, size.1) * scalar_y;

        let offset_x = self.client_offset_x;
        let offset_y = self.client_offset_y;

        x = clamp(x, offset_x, (size.0 * scalar_x) - offset_x);
        y = clamp(y, offset_y, (size.1 * scalar_y) - offset_y);

        x = (x - offset_x) * self.scalar_inv;
        y = (y - offset_y) * self.scalar_inv;

        let final_x = (x + self.port.offset_x as f32 * self.scalar_tpcoords) / self.scalar_tpcoords;
        let final_y = (y + self.port.offset_y as f32 * self.scalar_tpcoords) / self.scalar_tpcoords;
        Some((final_x, final_y))
    }

    pub fn monitor_touch_port(&self, coords: &mut (f32, f32)) -> Option<TouchPort> {
        let monitor_logical_width =
            (self.port.width as f32 * self.scalar_inv) / self.scalar_tpcoords;
        let monitor_logical_height =
            (self.port.height as f32 * self.scalar_inv) / self.scalar_tpcoords;
        if monitor_logical_width <= 0.0 || monitor_logical_height <= 0.0 {
            warn!("Ignoring touch/pen input due to invalid logical touch dimensions");
            return None;
        }

        coords.0 = (coords.0 - self.port.offset_x as f32) / monitor_logical_width;
        coords.1 = (coords.1 - self.port.offset_y as f32) / monitor_logical_height;

        Some(TouchPort {
            offset_x: self.port.offset_x,
            offset_y: self.port.offset_y,
            width: monitor_logical_width as i32,
            height: monitor_logical_height as i32,
            logical_width: monitor_logical_width as i32,
            logical_height: monitor_logical_height as i32,
            env_offset_x: 0,
            env_offset_y: 0,
        })
    }

    pub fn prepare_absolute_pointer(
        &self,
        x: f32,
        y: f32,
        rotation: u16,
        contact_area_major: f32,
        contact_area_minor: f32,
    ) -> Option<AbsolutePointer> {
        let mut coords = self.client_to_touchport(
            (
                clamp(x, 0.0, 1.0) * NORMALIZED_RANGE,
                clamp(y, 0.0, 1.0) * NORMALIZED_RANGE,
            ),
            (NORMALIZED_RANGE, NORMALIZED_RANGE),
        )?;

        let touch_port = self.monitor_touch_port(&mut coords)?;

        let mut rotation = rotation;
        if rotation != LI_ROT_UNKNOWN {
            rotation %= 360;
        }

        let contact_area = scale_client_contact_area(
            (
                clamp(contact_area_major, 0.0, 1.0) * NORMALIZED_RANGE,
                clamp(contact_area_minor, 0.0, 1.0) * NORMALIZED_RANGE,
            ),
            rotation,
            (
                touch_port.width as f32 / NORMALIZED_RANGE,
                touch_port.height as f32 / NORMALIZED_RANGE,
            ),
        );

        Some(AbsolutePointer {
            touch_port,
            coords,
            rotation,
            contact_area,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display_4k() -> DisplayGeometry {
        DisplayGeometry {
            width: 3840,
            height: 2160,
            env_width: 3840,
            env_height: 2160,
            ..DisplayGeometry::default()
        }
    }

    #[test]
    fn default_port_is_uninitialized_with_unit_scalars() {
        let port = StreamTouchPort::default();
        assert!(!port.is_initialized());
        assert_eq!(port.scalar_inv, 1.0);
        assert_eq!(port.scalar_tpcoords, 1.0);
        assert_eq!(port.client_to_touchport((1.0, 1.0), (10.0, 10.0)), None);
    }

    #[test]
    fn clamp_follows_the_standard_library_semantics_even_with_inverted_bounds() {
        assert_eq!(clamp(5.0, 0.0, 10.0), 5.0);
        assert_eq!(clamp(-5.0, 0.0, 10.0), 0.0);
        assert_eq!(clamp(15.0, 0.0, 10.0), 10.0);
        assert_eq!(clamp(5.0, 8.0, 2.0), 8.0);
        assert_eq!(clamp(9.0, 8.0, 2.0), 2.0);
        assert!(clamp(f32::NAN, 0.0, 1.0).is_nan());
    }

    #[test]
    fn half_size_stream_maps_back_to_native_pixels() {
        let port = StreamTouchPort::from_display(&display_4k(), 1920, 1080);
        assert!(port.is_initialized());
        assert_eq!(port.scalar_inv, 2.0);
        assert_eq!(port.scalar_tpcoords, 1.0);
        assert_eq!(port.client_offset_x, 0.0);
        assert_eq!(port.client_offset_y, 0.0);

        let center = port
            .client_to_touchport((960.0, 540.0), (1920.0, 1080.0))
            .unwrap();
        assert_eq!(center, (1920.0, 1080.0));
        let corner = port
            .client_to_touchport((1920.0, 1080.0), (1920.0, 1080.0))
            .unwrap();
        assert_eq!(corner, (3840.0, 2160.0));
        let outside = port
            .client_to_touchport((-50.0, 5000.0), (1920.0, 1080.0))
            .unwrap();
        assert_eq!(outside, (0.0, 2160.0));
    }

    #[test]
    fn letterboxed_stream_removes_the_client_offset() {
        let port = StreamTouchPort::from_display(&display_4k(), 1920, 1200);
        assert_eq!(port.client_offset_x, 0.0);
        assert_eq!(port.client_offset_y, 60.0);
        assert_eq!(port.scalar_inv, 2.0);

        let center = port
            .client_to_touchport((960.0, 600.0), (1920.0, 1200.0))
            .unwrap();
        assert_eq!(center, (1920.0, 1080.0));
        let top = port
            .client_to_touchport((0.0, 0.0), (1920.0, 1200.0))
            .unwrap();
        assert_eq!(top, (0.0, 0.0));
    }

    #[test]
    fn display_offset_shifts_the_final_coordinates() {
        let mut display = display_4k();
        display.offset_x = 3840;
        display.env_width = 7680;
        let port = StreamTouchPort::from_display(&display, 1920, 1080);
        let center = port
            .client_to_touchport((960.0, 540.0), (1920.0, 1080.0))
            .unwrap();
        assert_eq!(center, (5760.0, 1080.0));
        assert_eq!(port.platform_port().offset_x, 3840);
        assert_eq!(port.platform_port().width, 7680);
        assert_eq!(port.platform_port().height, 2160);
    }

    #[test]
    fn logical_environment_overrides_the_platform_port_size() {
        let mut display = display_4k();
        display.logical_width = 1920;
        display.logical_height = 1080;
        display.env_logical_width = 1920;
        display.env_logical_height = 1080;
        let port = StreamTouchPort::from_display(&display, 1920, 1080);
        assert_eq!(port.scalar_tpcoords, 2.0);
        assert_eq!(port.env_logical_width, 1920);
        let platform = port.platform_port();
        assert_eq!((platform.width, platform.height), (1920, 1080));
        assert_eq!(platform.logical_width, 1920);
    }

    #[test]
    fn logical_dimensions_are_ignored_unless_all_four_are_set() {
        let mut display = display_4k();
        display.logical_width = 1920;
        display.logical_height = 1080;
        let port = StreamTouchPort::from_display(&display, 1920, 1080);
        assert_eq!(port.scalar_tpcoords, 1.0);
        assert_eq!(port.env_logical_width, 0);
    }

    #[test]
    fn absolute_pointer_normalizes_coordinates_to_the_monitor() {
        let port = StreamTouchPort::from_display(&display_4k(), 1920, 1080);
        let pointer = port
            .prepare_absolute_pointer(0.5, 0.25, 90, 0.0, 0.0)
            .unwrap();
        assert_eq!(pointer.touch_port.width, 3840);
        assert_eq!(pointer.touch_port.height, 2160);
        assert_eq!(pointer.touch_port.logical_width, 3840);
        assert_eq!(pointer.touch_port.env_offset_x, 0);
        assert!((pointer.coords.0 - 0.5).abs() < 1e-4);
        assert!((pointer.coords.1 - 0.25).abs() < 1e-4);
        assert_eq!(pointer.rotation, 90);
        assert_eq!(pointer.contact_area, (0.0, 0.0));
    }

    #[test]
    fn absolute_pointer_wraps_rotation_but_keeps_unknown() {
        let port = StreamTouchPort::from_display(&display_4k(), 1920, 1080);
        let wrapped = port
            .prepare_absolute_pointer(0.5, 0.5, 450, 0.0, 0.0)
            .unwrap();
        assert_eq!(wrapped.rotation, 90);
        let unknown = port
            .prepare_absolute_pointer(0.5, 0.5, LI_ROT_UNKNOWN, 0.0, 0.0)
            .unwrap();
        assert_eq!(unknown.rotation, LI_ROT_UNKNOWN);
    }

    #[test]
    fn absolute_pointer_needs_an_initialized_port() {
        assert_eq!(
            StreamTouchPort::default().prepare_absolute_pointer(0.5, 0.5, 0, 0.0, 0.0),
            None
        );
    }

    #[test]
    fn contact_area_scales_by_the_monitor_size() {
        let (major, minor) = scale_client_contact_area((65535.0, 0.0), 0, (0.5, 0.25));
        assert!((major - 32767.5).abs() < 1.0);
        assert!((minor - 16383.75).abs() < 1.0);

        let (major, minor) = scale_client_contact_area((100.0, 50.0), LI_ROT_UNKNOWN, (2.0, 2.0));
        let expected_major = {
            let angle = std::f32::consts::FRAC_PI_4;
            let x = 100.0 * angle.cos() * 2.0;
            let y = 100.0 * angle.sin() * 2.0;
            (x * x + y * y).sqrt()
        };
        assert!((major - expected_major).abs() < 0.01);
        assert!((minor - 100.0).abs() < 0.01);
    }
}
