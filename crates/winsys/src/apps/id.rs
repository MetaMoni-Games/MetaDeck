use std::fs::File;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::apps::image::{default_app_image_path, validate_app_image_path};

const CRC32_POLYNOMIAL_REFLECTED: u32 = 0xEDB8_8320;

const fn build_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 != 0 {
                (value >> 1) ^ CRC32_POLYNOMIAL_REFLECTED
            } else {
                value >> 1
            };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
}

const CRC32_TABLE: [u32; 256] = build_crc32_table();

pub fn calculate_crc32(input: &[u8]) -> u32 {
    let mut remainder: u32 = 0xFFFF_FFFF;
    for byte in input {
        let index = ((remainder ^ u32::from(*byte)) & 0xFF) as usize;
        remainder = (remainder >> 8) ^ CRC32_TABLE[index];
    }
    remainder ^ 0xFFFF_FFFF
}

pub fn calculate_sha256(filename: &Path) -> String {
    let mut hasher = Sha256::new();
    if let Ok(mut file) = File::open(filename) {
        let mut buffer = vec![0u8; 1024 * 16];
        loop {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => hasher.update(&buffer[..count]),
                Err(_) => break,
            }
        }
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn app_id_from_input(input: &str) -> String {
    let truncated = calculate_crc32(input.as_bytes()) as i32;
    truncated.wrapping_abs().to_string()
}

pub fn calculate_app_id(
    app_name: &str,
    app_image_path: &str,
    index: i32,
    assets_dir: &Path,
) -> (String, String) {
    let mut input_no_index = String::from(app_name);
    let file_path = validate_app_image_path(app_image_path, assets_dir);
    if file_path != default_app_image_path(assets_dir) {
        input_no_index.push_str(&calculate_sha256(&file_path));
    }

    let input_with_index = format!("{input_no_index}{index}");
    (
        app_id_from_input(&input_no_index),
        app_id_from_input(&input_with_index),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_check_value() {
        assert_eq!(calculate_crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(calculate_crc32(b""), 0);
        assert_eq!(calculate_crc32(b"a"), 0xE8B7_BE43);
    }

    #[test]
    fn sha256_of_known_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("abc.bin");
        std::fs::write(&path, b"abc").expect("write");
        assert_eq!(
            calculate_sha256(&path),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            calculate_sha256(&dir.path().join("missing")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn app_id_is_abs_of_signed_crc() {
        assert_eq!(
            app_id_from_input("123456789"),
            (0xCBF4_3926u32 as i32).wrapping_abs().to_string()
        );
        assert_eq!(app_id_from_input("123456789"), "873187034");
        assert_eq!(
            app_id_from_input("a"),
            (0xE8B7_BE43u32 as i32).wrapping_abs().to_string()
        );
    }

    #[test]
    fn abs_of_i32_min_stays_negative_like_the_original() {
        assert_eq!(
            (0x8000_0000u32 as i32).wrapping_abs().to_string(),
            "-2147483648"
        );
    }

    #[test]
    fn ids_without_image_hash_only_the_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (without_index, with_index) = calculate_app_id("Desktop", "", 3, dir.path());
        assert_eq!(without_index, app_id_from_input("Desktop"));
        assert_eq!(with_index, app_id_from_input("Desktop3"));
    }

    #[test]
    fn ids_include_the_image_digest() {
        let dir = tempfile::tempdir().expect("tempdir");
        let png = dir.path().join("custom.png");
        let mut bytes = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend_from_slice(b"payload");
        std::fs::write(&png, &bytes).expect("write");
        let digest = calculate_sha256(&png);
        let (without_index, _) =
            calculate_app_id("Game", png.to_str().expect("utf8"), 0, dir.path());
        assert_eq!(without_index, app_id_from_input(&format!("Game{digest}")));
    }
}
