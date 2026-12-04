use meta_deck_capture::DisplayInfo;
use meta_deck_platform::TouchPort;

use crate::settings::ClientConfig;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoTouchPort {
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PortDisplay {
    pub width: i32,
    pub height: i32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub env_width: i32,
    pub env_height: i32,
    pub env_offset_x: i32,
    pub env_offset_y: i32,
    pub logical_width: i32,
    pub logical_height: i32,
    pub env_logical_width: i32,
    pub env_logical_height: i32,
}

impl PortDisplay {
    pub fn from_display_info(info: &DisplayInfo) -> Self {
        Self {
            width: info.width,
            height: info.height,
            offset_x: info.offset_x,
            offset_y: info.offset_y,
            env_width: info.env_width,
            env_height: info.env_height,
            ..Self::default()
        }
    }
}

pub fn make_port(display: &PortDisplay, config: &ClientConfig) -> VideoTouchPort {
    let wd = display.width as f32;
    let hd = display.height as f32;

    let wt = config.width as f32;
    let ht = config.height as f32;

    let scalar = (wt / wd).min(ht / hd);

    let mut scalar_tpcoords = 1.0_f32;
    let mut display_env_logical_width = 0;
    let mut display_env_logical_height = 0;
    if display.logical_width > 0
        && display.logical_height > 0
        && display.env_logical_width > 0
        && display.env_logical_height > 0
    {
        let lwd = display.logical_width as f32;
        let lhd = display.logical_height as f32;
        scalar_tpcoords = (wd / lwd).min(hd / lhd);
        display_env_logical_width = display.env_logical_width;
        display_env_logical_height = display.env_logical_height;
    }

    let w2 = scalar * wd;
    let h2 = scalar * hd;

    let offset_x = (config.width as f32 - w2) * 0.5;
    let offset_y = (config.height as f32 - h2) * 0.5;

    VideoTouchPort {
        port: TouchPort {
            offset_x: display.offset_x,
            offset_y: display.offset_y,
            width: config.width,
            height: config.height,
            logical_width: display.logical_width,
            logical_height: display.logical_height,
            env_offset_x: display.env_offset_x,
            env_offset_y: display.env_offset_y,
        },
        env_width: display.env_width,
        env_height: display.env_height,
        client_offset_x: offset_x,
        client_offset_y: offset_y,
        scalar_inv: 1.0 / scalar,
        scalar_tpcoords,
        env_logical_width: display_env_logical_width,
        env_logical_height: display_env_logical_height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(width: i32, height: i32) -> ClientConfig {
        ClientConfig {
            width,
            height,
            framerate: 60,
            framerate_x100: 0,
            bitrate: 10000,
            slices_per_frame: 1,
            num_ref_frames: 0,
            encoder_csc_mode: 0,
            video_format: 0,
            dynamic_range: 0,
            chroma_sampling_type: 0,
            enable_intra_refresh: 0,
        }
    }

    fn display_4k() -> PortDisplay {
        PortDisplay {
            width: 3840,
            height: 2160,
            env_width: 3840,
            env_height: 2160,
            ..PortDisplay::default()
        }
    }

    #[test]
    fn same_aspect_ratio_has_no_client_offset() {
        let port = make_port(&display_4k(), &client(1920, 1080));
        assert_eq!(port.client_offset_x, 0.0);
        assert_eq!(port.client_offset_y, 0.0);
        assert_eq!(port.scalar_inv, 2.0);
        assert_eq!(port.scalar_tpcoords, 1.0);
        assert_eq!(port.port.width, 1920);
        assert_eq!(port.port.height, 1080);
        assert_eq!(port.env_width, 3840);
        assert_eq!(port.env_logical_width, 0);
    }

    #[test]
    fn narrower_client_is_letterboxed_vertically() {
        let port = make_port(&display_4k(), &client(1280, 1000));
        let scalar = 1280.0_f32 / 3840.0;
        assert_eq!(port.scalar_inv, 1.0 / scalar);
        assert_eq!(port.client_offset_x, 0.0);
        assert_eq!(port.client_offset_y, (1000.0 - scalar * 2160.0) * 0.5);
    }

    #[test]
    fn wider_client_is_pillarboxed_horizontally() {
        let port = make_port(&display_4k(), &client(2000, 1080));
        let scalar = 1080.0_f32 / 2160.0;
        assert_eq!(port.client_offset_x, (2000.0 - scalar * 3840.0) * 0.5);
        assert_eq!(port.client_offset_y, 0.0);
    }

    #[test]
    fn logical_size_changes_the_touch_port_coordinates() {
        let mut display = display_4k();
        display.logical_width = 2560;
        display.logical_height = 1440;
        display.env_logical_width = 2560;
        display.env_logical_height = 1440;
        display.env_offset_x = 5;
        display.offset_x = 7;
        let port = make_port(&display, &client(1920, 1080));
        assert_eq!(port.scalar_tpcoords, 1.5);
        assert_eq!(port.env_logical_width, 2560);
        assert_eq!(port.env_logical_height, 1440);
        assert_eq!(port.port.logical_width, 2560);
        assert_eq!(port.port.env_offset_x, 5);
        assert_eq!(port.port.offset_x, 7);
    }

    #[test]
    fn incomplete_logical_size_keeps_the_defaults() {
        let mut display = display_4k();
        display.logical_width = 2560;
        display.logical_height = 1440;
        let port = make_port(&display, &client(1920, 1080));
        assert_eq!(port.scalar_tpcoords, 1.0);
        assert_eq!(port.env_logical_width, 0);
        assert_eq!(port.port.logical_width, 2560);
    }
}
