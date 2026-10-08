//! Images that travel with a prompt: between the bytes gpui draws, the
//! base64 the agents exchange, and files on disk.

use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use codeg_lib::acp::types::PromptInputBlock;
use gpui_kit::{Image, ImageFormat};

/// Larger than this, a file is not attached: agents refuse such images, and
/// the bytes would sit in memory twice (as they are, and as base64).
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;

const FORMATS: [(ImageFormat, &str, &[&str]); 7] = [
    (ImageFormat::Png, "image/png", &["png"]),
    (ImageFormat::Jpeg, "image/jpeg", &["jpg", "jpeg"]),
    (ImageFormat::Webp, "image/webp", &["webp"]),
    (ImageFormat::Gif, "image/gif", &["gif"]),
    (ImageFormat::Svg, "image/svg+xml", &["svg"]),
    (ImageFormat::Bmp, "image/bmp", &["bmp"]),
    (ImageFormat::Tiff, "image/tiff", &["tif", "tiff"]),
];

fn mime_of(format: ImageFormat) -> &'static str {
    FORMATS.iter().find(|(known, ..)| *known == format).map_or("application/octet-stream", |(_, mime, _)| mime)
}

/// An image as an agent sent or stored it: base64, with its media type.
/// `None` for a type that cannot be drawn, or data that is not base64.
pub fn from_base64(data: &str, mime: &str) -> Option<Arc<Image>> {
    let mime = mime.split(';').next().unwrap_or_default().trim();
    let format = FORMATS.iter().find(|(_, known, _)| known.eq_ignore_ascii_case(mime))?.0;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
    (!bytes.is_empty()).then(|| Arc::new(Image::from_bytes(format, bytes)))
}

/// The image file at `path`, told by its extension. `None` for anything
/// else, for a file that cannot be read, and for one over [`MAX_BYTES`].
pub fn from_file(path: &Path) -> Option<Arc<Image>> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let format = FORMATS.iter().find(|(_, _, known)| known.contains(&extension.as_str()))?.0;
    if std::fs::metadata(path).ok()?.len() > MAX_BYTES {
        return None;
    }
    Some(Arc::new(Image::from_bytes(format, std::fs::read(path).ok()?)))
}

/// The image as part of a prompt.
pub fn to_block(image: &Image) -> PromptInputBlock {
    PromptInputBlock::Image {
        data: base64::engine::general_purpose::STANDARD.encode(&image.bytes),
        mime_type: mime_of(image.format).to_string(),
        uri: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{from_base64, from_file, to_block, MAX_BYTES};
    use codeg_lib::acp::types::PromptInputBlock;
    use gpui_kit::ImageFormat;

    /// A 1×1 PNG.
    const PIXEL: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    #[test]
    fn an_image_survives_the_trip_to_an_agent_and_back() {
        let image = from_base64(PIXEL, "image/png").expect("a PNG");
        assert_eq!(image.format, ImageFormat::Png);
        assert!(image.bytes.starts_with(b"\x89PNG"));
        let PromptInputBlock::Image { data, mime_type, uri } = to_block(&image) else { panic!("an image block") };
        assert_eq!((data.as_str(), mime_type.as_str(), uri), (PIXEL, "image/png", None));

        // Media types come with parameters and in any case.
        assert!(from_base64(PIXEL, "IMAGE/PNG; charset=binary").is_some());
        // What cannot be drawn is not an image here.
        assert!(from_base64(PIXEL, "application/pdf").is_none());
        assert!(from_base64("not base64!", "image/png").is_none());
        assert!(from_base64("", "image/png").is_none());
    }

    #[test]
    fn a_file_is_an_image_by_its_extension_and_within_the_size_limit() {
        use base64::Engine as _;
        let dir = tempfile::tempdir().unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(PIXEL).unwrap();
        let shot = dir.path().join("Shot.JPEG");
        std::fs::write(&shot, &bytes).unwrap();
        assert_eq!(from_file(&shot).map(|image| image.format), Some(ImageFormat::Jpeg));

        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, "hi").unwrap();
        assert!(from_file(&notes).is_none());
        assert!(from_file(&dir.path().join("missing.png")).is_none());

        let huge = dir.path().join("huge.png");
        std::fs::File::create(&huge).unwrap().set_len(MAX_BYTES + 1).unwrap();
        assert!(from_file(&huge).is_none());
    }
}
