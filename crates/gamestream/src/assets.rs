use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_APP_IMAGE: &str = "box.png";
pub const OLD_STEAM_IMAGE_PATH: &str = "./assets/steam.png";

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

const BOX_PNG: &[u8] = include_bytes!("../../winsys/assets/box.png");
const DESKTOP_PNG: &[u8] = include_bytes!("../../winsys/assets/desktop.png");
const DESKTOP_ALT_PNG: &[u8] = include_bytes!("../../winsys/assets/desktop-alt.png");
const STEAM_PNG: &[u8] = include_bytes!("../../winsys/assets/steam.png");

fn embedded(name: &str) -> Option<&'static [u8]> {
    match name {
        "box.png" => Some(BOX_PNG),
        "desktop.png" => Some(DESKTOP_PNG),
        "desktop-alt.png" => Some(DESKTOP_ALT_PNG),
        "steam.png" => Some(STEAM_PNG),
        _ => None,
    }
}

fn has_png_signature(bytes: &[u8]) -> bool {
    bytes.len() >= PNG_SIGNATURE.len() && bytes[..PNG_SIGNATURE.len()] == PNG_SIGNATURE
}

fn read_valid_png(path: &Path) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = fs::read(path).ok()?;
    if has_png_signature(&bytes) {
        return Some(bytes);
    }
    tracing::warn!("Invalid PNG file at path [{}]", path.display());
    None
}

enum Lookup {
    Missing,
    Invalid,
    Found(Vec<u8>),
}

#[derive(Debug, Clone, Default)]
pub struct AssetStore {
    assets_dir: Option<PathBuf>,
}

impl AssetStore {
    pub fn new(assets_dir: Option<PathBuf>) -> Self {
        Self { assets_dir }
    }

    pub fn default_image() -> &'static [u8] {
        BOX_PNG
    }

    fn lookup(&self, relative: &str) -> Lookup {
        if let Some(directory) = &self.assets_dir {
            let full_path: PathBuf = directory.join(relative);
            if full_path.exists() {
                return match read_valid_png(&full_path) {
                    Some(bytes) => Lookup::Found(bytes),
                    None => Lookup::Invalid,
                };
            }
        }
        match embedded(relative) {
            Some(bytes) => Lookup::Found(bytes.to_vec()),
            None => Lookup::Missing,
        }
    }

    pub fn app_image(&self, image_path: &str) -> Vec<u8> {
        let default_image: Vec<u8> = BOX_PNG.to_vec();
        if image_path.is_empty() {
            return default_image;
        }

        let extension: String = Path::new(image_path)
            .extension()
            .map(|extension| format!(".{}", extension.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        if extension != ".png" {
            return default_image;
        }

        match self.lookup(image_path) {
            Lookup::Found(bytes) => return bytes,
            Lookup::Invalid => return default_image,
            Lookup::Missing => {}
        }

        if image_path == OLD_STEAM_IMAGE_PATH {
            return match self.lookup("steam.png") {
                Lookup::Found(bytes) => bytes,
                Lookup::Invalid | Lookup::Missing => STEAM_PNG.to_vec(),
            };
        }

        let direct_path: &Path = Path::new(image_path);
        if !direct_path.exists() {
            tracing::warn!("Couldn't find app image at path [{image_path}]");
            return default_image;
        }
        read_valid_png(direct_path).unwrap_or(default_image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(path: &Path, tail: &[u8]) {
        let mut bytes: Vec<u8> = PNG_SIGNATURE.to_vec();
        bytes.extend_from_slice(tail);
        fs::write(path, bytes).expect("write png");
    }

    #[test]
    fn embedded_assets_are_pngs() {
        for name in ["box.png", "desktop.png", "desktop-alt.png", "steam.png"] {
            assert!(
                has_png_signature(embedded(name).expect("embedded")),
                "{name}"
            );
        }
        assert!(embedded("other.png").is_none());
        assert_eq!(AssetStore::default_image(), BOX_PNG);
        assert_eq!(DEFAULT_APP_IMAGE, "box.png");
    }

    #[test]
    fn empty_and_non_png_paths_use_the_default_box() {
        let store: AssetStore = AssetStore::new(None);
        assert_eq!(store.app_image(""), BOX_PNG);
        assert_eq!(store.app_image("cover.jpg"), BOX_PNG);
        assert_eq!(store.app_image("noextension"), BOX_PNG);
    }

    #[test]
    fn asset_names_resolve_to_the_embedded_images_without_an_assets_dir() {
        let store: AssetStore = AssetStore::new(None);
        assert_eq!(store.app_image("desktop.png"), DESKTOP_PNG);
        assert_eq!(store.app_image("steam.png"), STEAM_PNG);
        assert_eq!(store.app_image("./assets/steam.png"), STEAM_PNG);
        assert_eq!(store.app_image("unknown-name.png"), BOX_PNG);
    }

    #[test]
    fn assets_dir_files_win_over_embedded_ones_and_are_signature_checked() {
        let directory = tempfile::tempdir().expect("temp dir");
        write_png(&directory.path().join("desktop.png"), b"custom");
        fs::write(directory.path().join("steam.png"), b"not a png").expect("write");
        let store: AssetStore = AssetStore::new(Some(directory.path().to_path_buf()));
        let custom: Vec<u8> = store.app_image("desktop.png");
        assert!(custom.ends_with(b"custom"));
        assert_eq!(store.app_image("steam.png"), BOX_PNG);
        assert_eq!(store.app_image("./assets/steam.png"), STEAM_PNG);
    }

    #[test]
    fn direct_paths_are_used_only_when_they_exist_and_are_pngs() {
        let directory = tempfile::tempdir().expect("temp dir");
        let good: PathBuf = directory.path().join("good.png");
        let bad: PathBuf = directory.path().join("bad.png");
        write_png(&good, b"direct");
        fs::write(&bad, b"nope").expect("write");
        let store: AssetStore = AssetStore::new(None);
        assert!(
            store
                .app_image(&good.to_string_lossy())
                .ends_with(b"direct")
        );
        assert_eq!(store.app_image(&bad.to_string_lossy()), BOX_PNG);
        let missing: PathBuf = directory.path().join("missing.png");
        assert_eq!(store.app_image(&missing.to_string_lossy()), BOX_PNG);
    }
}
