use crate::layout::Viewport;
use crate::rotation::Rotation;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorGeometry {
    pub texture_width: i32,
    pub texture_height: i32,
    pub topleft_x: i32,
    pub topleft_y: i32,
    pub display_width: i32,
    pub display_height: i32,
    pub display_rotation: Rotation,
    pub visible: bool,
}

impl CursorGeometry {
    pub fn set_position(
        &mut self,
        topleft_x: i32,
        topleft_y: i32,
        display_width: i32,
        display_height: i32,
        display_rotation: Rotation,
        visible: bool,
    ) {
        self.topleft_x = topleft_x;
        self.topleft_y = topleft_y;
        self.display_width = display_width;
        self.display_height = display_height;
        self.display_rotation = display_rotation;
        self.visible = visible;
    }

    pub fn set_texture_size(&mut self, texture_width: i32, texture_height: i32) {
        self.texture_width = texture_width;
        self.texture_height = texture_height;
    }

    pub fn viewport(&self) -> Viewport {
        let (x, y, width, height) = match self.display_rotation {
            Rotation::Unspecified | Rotation::Identity => (
                self.topleft_x,
                self.topleft_y,
                self.texture_width,
                self.texture_height,
            ),
            Rotation::Rotate90 => (
                self.topleft_y,
                self.display_width - self.texture_width - self.topleft_x,
                self.texture_height,
                self.texture_width,
            ),
            Rotation::Rotate180 => (
                self.display_width - self.texture_width - self.topleft_x,
                self.display_height - self.texture_height - self.topleft_y,
                self.texture_width,
                self.texture_height,
            ),
            Rotation::Rotate270 => (
                self.display_height - self.texture_height - self.topleft_y,
                self.topleft_x,
                self.texture_height,
                self.texture_width,
            ),
        };
        Viewport {
            x: x as f32,
            y: y as f32,
            width: width as f32,
            height: height as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry(rotation: Rotation) -> CursorGeometry {
        let mut geometry = CursorGeometry::default();
        geometry.set_position(100, 40, 1920, 1080, rotation, true);
        geometry.set_texture_size(32, 48);
        geometry
    }

    fn rect(viewport: Viewport) -> (f32, f32, f32, f32) {
        (viewport.x, viewport.y, viewport.width, viewport.height)
    }

    #[test]
    fn identity_and_unspecified_place_the_cursor_at_the_pointer_position() {
        assert_eq!(
            rect(geometry(Rotation::Identity).viewport()),
            (100.0, 40.0, 32.0, 48.0)
        );
        assert_eq!(
            rect(geometry(Rotation::Unspecified).viewport()),
            (100.0, 40.0, 32.0, 48.0)
        );
    }

    #[test]
    fn rotate90_swaps_axes_and_dimensions() {
        assert_eq!(
            rect(geometry(Rotation::Rotate90).viewport()),
            (40.0, 1920.0 - 32.0 - 100.0, 48.0, 32.0)
        );
    }

    #[test]
    fn rotate180_mirrors_both_axes() {
        assert_eq!(
            rect(geometry(Rotation::Rotate180).viewport()),
            (1920.0 - 32.0 - 100.0, 1080.0 - 48.0 - 40.0, 32.0, 48.0)
        );
    }

    #[test]
    fn rotate270_swaps_axes_and_dimensions() {
        assert_eq!(
            rect(geometry(Rotation::Rotate270).viewport()),
            (1080.0 - 48.0 - 40.0, 100.0, 48.0, 32.0)
        );
    }

    #[test]
    fn default_geometry_is_hidden_and_empty() {
        let geometry = CursorGeometry::default();
        assert!(!geometry.visible);
        assert_eq!(rect(geometry.viewport()), (0.0, 0.0, 0.0, 0.0));
    }
}
