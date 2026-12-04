use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use tracing::warn;

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
const LEGACY_STEAM_IMAGE_PATH: &str = "./assets/steam.png";

const DEFAULT_ASSETS: [(&str, &[u8]); 4] = [
    ("box.png", include_bytes!("../../assets/box.png")),
    ("desktop.png", include_bytes!("../../assets/desktop.png")),
    (
        "desktop-alt.png",
        include_bytes!("../../assets/desktop-alt.png"),
    ),
    ("steam.png", include_bytes!("../../assets/steam.png")),
];

pub fn install_default_assets(assets_dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(assets_dir)?;
    for (name, bytes) in DEFAULT_ASSETS {
        let target = assets_dir.join(name);
        let up_to_date = std::fs::read(&target)
            .map(|existing| existing == bytes)
            .unwrap_or(false);
        if !up_to_date {
            std::fs::write(&target, bytes)?;
        }
    }
    Ok(())
}

pub fn default_app_image_path(assets_dir: &Path) -> PathBuf {
    assets_dir.join("box.png")
}

pub fn check_valid_png(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 8];
    match file.read_exact(&mut header) {
        Ok(()) => header == PNG_SIGNATURE,
        Err(_) => false,
    }
}

pub fn validate_app_image_path(app_image_path: &str, assets_dir: &Path) -> PathBuf {
    if app_image_path.is_empty() {
        return default_app_image_path(assets_dir);
    }

    let image_extension = Path::new(app_image_path)
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy().to_lowercase()))
        .unwrap_or_default();

    if image_extension != ".png" {
        return default_app_image_path(assets_dir);
    }

    let full_image_path = assets_dir.join(app_image_path);
    if full_image_path.exists() {
        if !check_valid_png(&full_image_path) {
            warn!("Invalid PNG file at path [{}]", full_image_path.display());
            return default_app_image_path(assets_dir);
        }
        return full_image_path;
    }

    if app_image_path == LEGACY_STEAM_IMAGE_PATH {
        return assets_dir.join("steam.png");
    }

    if !Path::new(app_image_path).exists() {
        warn!("Couldn't find app image at path [{}]", app_image_path);
        return default_app_image_path(assets_dir);
    }

    if !check_valid_png(Path::new(app_image_path)) {
        warn!("Invalid PNG file at path [{}]", app_image_path);
        return default_app_image_path(assets_dir);
    }

    PathBuf::from(app_image_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(path: &Path) {
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.extend_from_slice(b"rest");
        std::fs::write(path, bytes).expect("write png");
    }

    #[test]
    fn embedded_assets_are_valid_pngs() {
        for (name, bytes) in DEFAULT_ASSETS {
            assert_eq!(&bytes[..8], &PNG_SIGNATURE, "{name}");
        }
    }

    #[test]
    fn install_default_assets_writes_all_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let assets = dir.path().join("assets");
        install_default_assets(&assets).expect("install");
        for (name, bytes) in DEFAULT_ASSETS {
            assert_eq!(std::fs::read(assets.join(name)).expect("read"), bytes);
        }
        std::fs::write(assets.join("box.png"), b"x").expect("tamper");
        install_default_assets(&assets).expect("reinstall");
        assert_eq!(
            std::fs::read(assets.join("box.png")).expect("read"),
            DEFAULT_ASSETS[0].1
        );
    }

    #[test]
    fn empty_and_non_png_use_default() {
        let assets = Path::new("assets");
        assert_eq!(validate_app_image_path("", assets), assets.join("box.png"));
        assert_eq!(
            validate_app_image_path("photo.jpg", assets),
            assets.join("box.png")
        );
        assert_eq!(
            validate_app_image_path("noext", assets),
            assets.join("box.png")
        );
    }

    #[test]
    fn relative_name_resolves_inside_assets() {
        let dir = tempfile::tempdir().expect("tempdir");
        install_default_assets(dir.path()).expect("install");
        assert_eq!(
            validate_app_image_path("desktop.png", dir.path()),
            dir.path().join("desktop.png")
        );
        assert_eq!(
            validate_app_image_path("STEAM.PNG", dir.path()),
            dir.path().join("STEAM.PNG")
        );
    }

    #[test]
    fn invalid_png_in_assets_falls_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("bad.png"), b"not a png at all").expect("write");
        assert_eq!(
            validate_app_image_path("bad.png", dir.path()),
            dir.path().join("box.png")
        );
        std::fs::write(dir.path().join("short.png"), b"abc").expect("write");
        assert_eq!(
            validate_app_image_path("short.png", dir.path()),
            dir.path().join("box.png")
        );
    }

    #[test]
    fn legacy_steam_path_maps_to_asset() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            validate_app_image_path("./assets/steam.png", dir.path()),
            dir.path().join("steam.png")
        );
    }

    #[test]
    fn external_png_is_returned_as_given() {
        let assets = tempfile::tempdir().expect("tempdir");
        let other = tempfile::tempdir().expect("tempdir");
        let png = other.path().join("mine.png");
        write_png(&png);
        let given = png.to_str().expect("utf8");
        assert_eq!(validate_app_image_path(given, assets.path()), png);
    }

    #[test]
    fn missing_and_invalid_external_fall_back() {
        let assets = tempfile::tempdir().expect("tempdir");
        let other = tempfile::tempdir().expect("tempdir");
        let missing = other.path().join("missing.png");
        assert_eq!(
            validate_app_image_path(missing.to_str().expect("utf8"), assets.path()),
            assets.path().join("box.png")
        );
        let bad = other.path().join("bad.png");
        std::fs::write(&bad, b"garbage-garbage").expect("write");
        assert_eq!(
            validate_app_image_path(bad.to_str().expect("utf8"), assets.path()),
            assets.path().join("box.png")
        );
    }
}
