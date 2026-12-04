use tracing::{error, warn};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeType {
    Monochrome,
    Color,
    MaskedColor,
    Unknown(u32),
}

impl ShapeType {
    pub fn from_dxgi(value: u32) -> ShapeType {
        match value {
            1 => ShapeType::Monochrome,
            2 => ShapeType::Color,
            4 => ShapeType::MaskedColor,
            other => ShapeType::Unknown(other),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerShape {
    pub shape_type: ShapeType,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
}

const INVERTED: u32 = 0xFFFF_FFFF;
const TRANSPARENT: u32 = 0;
const BLACK: u32 = 0xFF00_0000;
const WHITE: u32 = 0xFFFF_FFFF;

fn map_pixels(image: &[u8], mut mapping: impl FnMut(u32) -> u32) -> Vec<u8> {
    let mut output = image.to_vec();
    for chunk in output.as_chunks_mut::<4>().0 {
        let pixel = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        chunk.copy_from_slice(&mapping(pixel).to_le_bytes());
    }
    output
}

fn monochrome_image(
    image: &[u8],
    shape: PointerShape,
    mut color_for: impl FnMut(u8) -> u32,
) -> Vec<u8> {
    let height = shape.height / 2;
    let pixel_count = (shape.width * height) as usize;
    let mut output = vec![0u8; pixel_count * 4];

    let bytes = (shape.pitch * height) as usize;
    let mut pixel_index = 0usize;

    for byte_index in 0..bytes {
        let and_byte = image.get(byte_index).copied().unwrap_or(0);
        let xor_byte = image.get(byte_index + bytes).copied().unwrap_or(0);

        for bit_index in (0..8).rev() {
            if pixel_index >= pixel_count {
                break;
            }
            let bit = 1u8 << bit_index;
            let color_type =
                u8::from(and_byte & bit != 0) + if xor_byte & bit != 0 { 2 } else { 0 };
            let color = color_for(color_type);
            output[pixel_index * 4..pixel_index * 4 + 4].copy_from_slice(&color.to_le_bytes());
            pixel_index += 1;
        }
    }

    output
}

pub fn make_cursor_xor_image(image: &[u8], shape: PointerShape) -> Vec<u8> {
    match shape.shape_type {
        ShapeType::Color => Vec::new(),
        ShapeType::MaskedColor => map_pixels(image, |pixel| {
            let alpha = ((pixel >> 24) & 0xFF) as u8;
            match alpha {
                0xFF => pixel,
                0x00 => TRANSPARENT,
                other => {
                    warn!("Illegal alpha value in masked color cursor: {other}");
                    pixel
                }
            }
        }),
        ShapeType::Monochrome => monochrome_image(image, shape, |color_type| match color_type {
            3 => INVERTED,
            _ => TRANSPARENT,
        }),
        ShapeType::Unknown(value) => {
            error!("Invalid cursor shape type: {value}");
            Vec::new()
        }
    }
}

pub fn make_cursor_alpha_image(image: &[u8], shape: PointerShape) -> Vec<u8> {
    match shape.shape_type {
        ShapeType::MaskedColor => map_pixels(image, |pixel| {
            let alpha = ((pixel >> 24) & 0xFF) as u8;
            match alpha {
                0xFF => TRANSPARENT,
                0x00 => pixel | 0xFF00_0000,
                other => {
                    warn!("Illegal alpha value in masked color cursor: {other}");
                    pixel
                }
            }
        }),
        ShapeType::Color => image.to_vec(),
        ShapeType::Monochrome => monochrome_image(image, shape, |color_type| match color_type {
            0 => BLACK,
            2 => WHITE,
            _ => TRANSPARENT,
        }),
        ShapeType::Unknown(value) => {
            error!("Invalid cursor shape type: {value}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(image: &[u8]) -> Vec<u32> {
        image
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .collect()
    }

    fn bytes(pixels: &[u32]) -> Vec<u8> {
        pixels
            .iter()
            .flat_map(|pixel| pixel.to_le_bytes())
            .collect()
    }

    fn shape(shape_type: ShapeType, width: u32, height: u32, pitch: u32) -> PointerShape {
        PointerShape {
            shape_type,
            width,
            height,
            pitch,
        }
    }

    #[test]
    fn shape_types_match_the_dxgi_values() {
        assert_eq!(ShapeType::from_dxgi(1), ShapeType::Monochrome);
        assert_eq!(ShapeType::from_dxgi(2), ShapeType::Color);
        assert_eq!(ShapeType::from_dxgi(4), ShapeType::MaskedColor);
        assert_eq!(ShapeType::from_dxgi(3), ShapeType::Unknown(3));
    }

    #[test]
    fn color_cursor_is_passed_through_for_alpha_and_has_no_xor_layer() {
        let image = bytes(&[0x80FF_0000, 0x0000_FF00]);
        let color = shape(ShapeType::Color, 2, 1, 8);
        assert_eq!(make_cursor_alpha_image(&image, color), image);
        assert!(make_cursor_xor_image(&image, color).is_empty());
    }

    #[test]
    fn masked_color_splits_into_opaque_alpha_pixels_and_xor_pixels() {
        let image = bytes(&[0xFF12_3456, 0x0065_4321]);
        let masked = shape(ShapeType::MaskedColor, 2, 1, 8);
        assert_eq!(
            pixels(&make_cursor_alpha_image(&image, masked)),
            vec![0x0000_0000, 0xFF65_4321]
        );
        assert_eq!(
            pixels(&make_cursor_xor_image(&image, masked)),
            vec![0xFF12_3456, 0x0000_0000]
        );
    }

    #[test]
    fn masked_color_with_illegal_alpha_keeps_the_pixel() {
        let image = bytes(&[0x8012_3456]);
        let masked = shape(ShapeType::MaskedColor, 1, 1, 4);
        assert_eq!(
            pixels(&make_cursor_alpha_image(&image, masked)),
            vec![0x8012_3456]
        );
        assert_eq!(
            pixels(&make_cursor_xor_image(&image, masked)),
            vec![0x8012_3456]
        );
    }

    #[test]
    fn monochrome_maps_and_xor_bits_to_black_white_transparent_and_inverted() {
        let image = vec![0b0011_0000u8, 0b0101_0000u8];
        let mono = shape(ShapeType::Monochrome, 8, 2, 1);
        let alpha = pixels(&make_cursor_alpha_image(&image, mono));
        let xor = pixels(&make_cursor_xor_image(&image, mono));
        assert_eq!(alpha.len(), 8);
        assert_eq!(xor.len(), 8);
        assert_eq!(alpha[0], BLACK);
        assert_eq!(alpha[1], WHITE);
        assert_eq!(alpha[2], TRANSPARENT);
        assert_eq!(alpha[3], TRANSPARENT);
        assert_eq!(xor[0], TRANSPARENT);
        assert_eq!(xor[1], TRANSPARENT);
        assert_eq!(xor[2], TRANSPARENT);
        assert_eq!(xor[3], INVERTED);
        for index in 4..8 {
            assert_eq!(alpha[index], BLACK);
            assert_eq!(xor[index], TRANSPARENT);
        }
    }

    #[test]
    fn monochrome_height_is_halved_for_the_and_xor_stack() {
        let image = vec![0u8; 8];
        let mono = shape(ShapeType::Monochrome, 8, 8, 1);
        assert_eq!(make_cursor_alpha_image(&image, mono).len(), 8 * 4 * 4);
        assert_eq!(make_cursor_xor_image(&image, mono).len(), 8 * 4 * 4);
    }

    #[test]
    fn unknown_shape_type_yields_nothing() {
        let image = vec![0u8; 16];
        let unknown = shape(ShapeType::Unknown(9), 2, 2, 8);
        assert!(make_cursor_alpha_image(&image, unknown).is_empty());
        assert!(make_cursor_xor_image(&image, unknown).is_empty());
    }

    #[test]
    fn truncated_monochrome_buffer_does_not_panic() {
        let image = vec![0xFFu8; 1];
        let mono = shape(ShapeType::Monochrome, 8, 4, 1);
        assert_eq!(make_cursor_alpha_image(&image, mono).len(), 8 * 2 * 4);
    }
}
