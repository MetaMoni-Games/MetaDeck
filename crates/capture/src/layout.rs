use windows::Win32::Graphics::Direct3D11::D3D11_VIEWPORT;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl From<Viewport> for D3D11_VIEWPORT {
    fn from(viewport: Viewport) -> D3D11_VIEWPORT {
        D3D11_VIEWPORT {
            TopLeftX: viewport.x,
            TopLeftY: viewport.y,
            Width: viewport.width,
            Height: viewport.height,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputLayout {
    pub y_or_yuv: [Viewport; 3],
    pub y_or_yuv_for_clear: [Viewport; 3],
    pub uv: Viewport,
    pub uv_for_clear: Viewport,
    pub subsample_offset: [f32; 2],
    pub downscaling: bool,
}

impl OutputLayout {
    pub fn new(
        display_width: i32,
        display_height: i32,
        output_width: i32,
        output_height: i32,
    ) -> OutputLayout {
        let downscaling = display_width > output_width || display_height > output_height;

        let in_width = display_width as f32;
        let in_height = display_height as f32;

        let scalar = (output_width as f32 / in_width).min(output_height as f32 / in_height);
        let out_width_f = in_width * scalar;
        let out_height_f = in_height * scalar;

        let offset_x = (output_width as f32 - out_width_f) / 2.0;
        let offset_y = (output_height as f32 - out_height_f) / 2.0;

        let plane_step = output_height as f32;

        let y = Viewport {
            x: offset_x,
            y: offset_y,
            width: out_width_f,
            height: out_height_f,
        };
        let mut u = y;
        u.y += plane_step;
        let mut v = u;
        v.y += plane_step;

        let clear_y = Viewport {
            x: 0.0,
            y: 0.0,
            width: output_width as f32,
            height: output_height as f32,
        };
        let mut clear_u = clear_y;
        clear_u.y += plane_step;
        let mut clear_v = clear_u;
        clear_v.y += plane_step;

        OutputLayout {
            y_or_yuv: [y, u, v],
            y_or_yuv_for_clear: [clear_y, clear_u, clear_v],
            uv: Viewport {
                x: offset_x / 2.0,
                y: offset_y / 2.0,
                width: out_width_f / 2.0,
                height: out_height_f / 2.0,
            },
            uv_for_clear: Viewport {
                x: 0.0,
                y: 0.0,
                width: output_width as f32 / 2.0,
                height: output_height as f32 / 2.0,
            },
            subsample_offset: [1.0 / out_width_f, 1.0 / out_height_f],
            downscaling,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport(x: f32, y: f32, width: f32, height: f32) -> Viewport {
        Viewport {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn same_aspect_downscale_fills_the_output() {
        let layout = OutputLayout::new(3840, 2160, 1920, 1080);
        assert_eq!(layout.y_or_yuv[0], viewport(0.0, 0.0, 1920.0, 1080.0));
        assert_eq!(layout.uv, viewport(0.0, 0.0, 960.0, 540.0));
        assert_eq!(
            layout.y_or_yuv_for_clear[0],
            viewport(0.0, 0.0, 1920.0, 1080.0)
        );
        assert_eq!(layout.uv_for_clear, viewport(0.0, 0.0, 960.0, 540.0));
        assert!(layout.downscaling);
        assert_eq!(layout.subsample_offset, [1.0 / 1920.0, 1.0 / 1080.0]);
    }

    #[test]
    fn wider_output_is_pillarboxed_without_changing_the_aspect_ratio() {
        let layout = OutputLayout::new(1920, 1080, 2000, 1080);
        assert_eq!(layout.y_or_yuv[0], viewport(40.0, 0.0, 1920.0, 1080.0));
        assert_eq!(layout.uv, viewport(20.0, 0.0, 960.0, 540.0));
        assert!(!layout.downscaling);
    }

    #[test]
    fn taller_output_is_letterboxed_and_centred() {
        let layout = OutputLayout::new(3840, 2160, 1280, 1024);
        let y = layout.y_or_yuv[0];
        assert_eq!(y.x, 0.0);
        assert!((y.width - 1280.0).abs() < 1e-3);
        assert!((y.height - 720.0).abs() < 1e-3);
        assert!((y.y - 152.0).abs() < 1e-3);
        assert!((layout.uv.y - 76.0).abs() < 1e-3);
        assert!((layout.uv.height - 360.0).abs() < 1e-3);
    }

    #[test]
    fn identical_sizes_are_not_downscaling_and_use_the_full_surface() {
        let layout = OutputLayout::new(1920, 1080, 1920, 1080);
        assert!(!layout.downscaling);
        assert_eq!(layout.y_or_yuv[0], viewport(0.0, 0.0, 1920.0, 1080.0));
    }

    #[test]
    fn upscaling_fits_inside_the_output() {
        let layout = OutputLayout::new(1280, 720, 3840, 2160);
        assert!(!layout.downscaling);
        assert_eq!(layout.y_or_yuv[0], viewport(0.0, 0.0, 3840.0, 2160.0));
    }

    #[test]
    fn one_axis_larger_counts_as_downscaling() {
        assert!(OutputLayout::new(1920, 1080, 1920, 800).downscaling);
        assert!(OutputLayout::new(1920, 1080, 1280, 1080).downscaling);
    }

    #[test]
    fn planar_viewports_are_stacked_by_the_output_height() {
        let layout = OutputLayout::new(1920, 1080, 1280, 720);
        assert_eq!(layout.y_or_yuv[0].y, 0.0);
        assert_eq!(layout.y_or_yuv[1].y, 720.0);
        assert_eq!(layout.y_or_yuv[2].y, 1440.0);
        assert_eq!(layout.y_or_yuv_for_clear[1].y, 720.0);
        assert_eq!(layout.y_or_yuv_for_clear[2].y, 1440.0);
        assert_eq!(layout.y_or_yuv[1].width, layout.y_or_yuv[0].width);
        assert_eq!(layout.y_or_yuv[2].height, layout.y_or_yuv[0].height);
    }

    #[test]
    fn d3d_viewport_uses_the_full_depth_range() {
        let converted: D3D11_VIEWPORT = viewport(1.0, 2.0, 3.0, 4.0).into();
        assert_eq!(converted.TopLeftX, 1.0);
        assert_eq!(converted.TopLeftY, 2.0);
        assert_eq!(converted.Width, 3.0);
        assert_eq!(converted.Height, 4.0);
        assert_eq!(converted.MinDepth, 0.0);
        assert_eq!(converted.MaxDepth, 1.0);
    }
}
