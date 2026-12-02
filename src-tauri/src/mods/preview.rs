//! Thumbnail selection for installed mods.
//!
//! A mod card or detail image may only come from an image whose file name
//! contains `preview` (case-insensitive). Everything else in a mod folder is a
//! texture or tooling artefact, and showing one reads as a flat colour or noise
//! instead of the mod.

use std::fs;
use std::path::Path;

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];
pub const MAX_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;

/// Lowercased extension when it is a supported image.
pub fn image_extension(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_string_lossy().to_ascii_lowercase();
    IMAGE_EXTENSIONS
        .contains(&extension.as_str())
        .then_some(extension)
}

/// True when a file stem names a preview. The name may be a prefix, suffix or
/// infix: `Preview.png`, `preview_01.jpg` and `xxx_preview.webp` all qualify.
pub fn is_preview_stem(stem: &str) -> bool {
    stem.to_ascii_lowercase().contains("preview")
}

/// Root-level preview images, best thumbnail first.
///
/// Only the mod root is read: nested images are textures, so a
/// `textures/body_diffuse.png` can never become a card image. The order is
/// deterministic: shortest name first, then case-insensitive alphabetical, so
/// `Preview.png` beats `Preview_2.png`, and equal stems fall back to the full
/// file name (`Preview.jpg` before `Preview.png`).
pub fn preview_images(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut images: Vec<(usize, String, String, String)> = entries
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_file() {
                return None;
            }

            let path = entry.path();
            image_extension(&path)?;

            let stem = path.file_stem()?.to_string_lossy().to_ascii_lowercase();
            if !is_preview_stem(&stem) {
                return None;
            }

            if entry.metadata().ok()?.len() > MAX_PREVIEW_BYTES {
                return None;
            }

            let file_name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();

            Some((
                stem.chars().count(),
                stem,
                file_name,
                path.to_string_lossy().to_string(),
            ))
        })
        .collect();

    images.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    images.into_iter().map(|(_, _, _, path)| path).collect()
}

/// The single image a card or detail panel should show, if any.
pub fn find_thumbnail(dir: &Path) -> Option<String> {
    preview_images(dir).into_iter().next()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_dir() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "zzmm-preview-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        preview_images(dir)
            .into_iter()
            .map(|path| {
                Path::new(&path)
                    .file_name()
                    .expect("file name")
                    .to_string_lossy()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn selects_an_image_whose_name_contains_preview() {
        let dir = temp_dir();
        fs::write(dir.join("Preview.png"), b"png").expect("preview");
        fs::write(dir.join("preview_01.jpg"), b"jpg").expect("preview");
        fs::write(dir.join("xxx_preview.webp"), b"webp").expect("preview");

        assert_eq!(
            names(&dir),
            vec!["Preview.png", "preview_01.jpg", "xxx_preview.webp"]
        );
        assert!(find_thumbnail(&dir).expect("thumbnail").ends_with("Preview.png"));

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ignores_every_image_without_preview_in_its_name() {
        let dir = temp_dir();
        fs::write(dir.join("body_diffuse.png"), b"diffuse").expect("diffuse");
        fs::write(dir.join("body_normal.png"), b"normal").expect("normal");
        fs::write(dir.join("body_light.png"), b"light").expect("light");
        fs::write(dir.join("body_material.png"), b"material").expect("material");
        fs::write(dir.join("thumbnail.png"), b"thumbnail").expect("thumbnail");
        fs::write(dir.join("cover.jpg"), b"cover").expect("cover");
        fs::write(dir.join("icon.png"), b"icon").expect("icon");
        fs::write(dir.join("frame_0001.png"), b"frame").expect("frame");
        fs::write(dir.join("readme.txt"), b"text").expect("text");
        fs::create_dir_all(dir.join("textures")).expect("textures dir");
        fs::write(dir.join("textures/preview_nested.png"), b"nested").expect("nested");

        assert!(names(&dir).is_empty());
        assert_eq!(find_thumbnail(&dir), None, "no preview means the placeholder");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn orders_multiple_previews_shortest_then_alphabetical() {
        let dir = temp_dir();
        for name in [
            "Preview_2.png",
            "preview_10.jpg",
            "Preview.png",
            "preview_01.jpg",
            "xx_preview.webp",
        ] {
            fs::write(dir.join(name), b"image").expect("image");
        }

        assert_eq!(
            names(&dir),
            vec![
                "Preview.png",
                "Preview_2.png",
                "preview_01.jpg",
                "preview_10.jpg",
                "xx_preview.webp",
            ]
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn preview_matching_is_case_insensitive_and_extension_aware() {
        let dir = temp_dir();
        fs::write(dir.join("PREVIEW.PNG"), b"image").expect("image");
        fs::write(dir.join("preview.bmp"), b"bmp").expect("unsupported");
        fs::write(dir.join("preview"), b"no extension").expect("no extension");

        assert_eq!(names(&dir), vec!["PREVIEW.PNG"]);

        fs::remove_dir_all(&dir).ok();
    }
}