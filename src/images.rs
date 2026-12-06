//! Shrink and re-encode images from foreign pages.
//! Original files are never stored or served.

use std::io::Cursor;

use image::{
    DynamicImage, ImageFormat, ImageReader, Limits, codecs::jpeg::JpegEncoder, imageops::FilterType,
};

pub const OG_MAX_WIDTH: u32 = 600;
pub const ICON_SIZE: u32 = 64;
/// Smaller preview images are mostly tracking pixels or placeholders.
const OG_MIN_SIZE: u32 = 50;
const MAX_DIMENSION: u32 = 10_000;
const MAX_ALLOC: u64 = 64 * 1024 * 1024;
/// Larger SVG favicons are unusual and expensive to render.
const MAX_SVG_BYTES: usize = 256 * 1024;

fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    if reader.format().is_none() {
        return Err("unknown image format".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    reader.decode().map_err(|error| error.to_string())
}

/// Preview image: at most 600 px wide, as JPEG.
/// Aspect ratio of the cards (width : height), like `aspect-ratio` in the frontend.
const CARD_RATIO: f64 = 1.91;

fn crop_to_card(image: DynamicImage) -> DynamicImage {
    let (width, height) = (image.width(), image.height());
    let target_height = (f64::from(width) / CARD_RATIO).round() as u32;
    // Do not crop small deviations (e.g. 1200×630).
    if f64::from(height) > f64::from(target_height) * 1.05 && target_height > 0 {
        image.crop_imm(0, (height - target_height) / 2, width, target_height)
    } else {
        let target_width = (f64::from(height) * CARD_RATIO).round() as u32;
        if f64::from(width) > f64::from(target_width) * 1.05 && target_width > 0 {
            image.crop_imm((width - target_width) / 2, 0, target_width, height)
        } else {
            image
        }
    }
}

pub fn process_og(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let image = decode(bytes)?;
    if image.width() < OG_MIN_SIZE || image.height() < OG_MIN_SIZE {
        return Err("image too small".into());
    }
    // The cards show the image centered at 1.91:1 ("cover"). Cropping first
    // saves a lot of memory while scaling (intermediate buffers) and, for very
    // tall or wide images, many times the file size.
    let image = crop_to_card(image);
    let image = if image.width() > OG_MAX_WIDTH {
        image.resize(OG_MAX_WIDTH, MAX_DIMENSION, FilterType::Triangle)
    } else {
        image
    };
    let rgb = flatten_on_white(&image);
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&rgb)
        .map_err(|error| error.to_string())?;
    Ok(out)
}

/// Favicon: fitted into 64×64 px, as PNG. SVG is rendered.
pub fn process_icon(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if looks_like_svg(bytes) {
        return render_svg(bytes);
    }
    let image = decode(bytes)?;
    let image = if image.width() > ICON_SIZE || image.height() > ICON_SIZE {
        image.resize(ICON_SIZE, ICON_SIZE, FilterType::Lanczos3)
    } else {
        image
    };
    let mut out = Cursor::new(Vec::new());
    image
        .to_rgba8()
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    Ok(out.into_inner())
}

fn flatten_on_white(image: &DynamicImage) -> image::RgbImage {
    let rgba = image.to_rgba8();
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (target, source) in rgb.pixels_mut().zip(rgba.pixels()) {
        let alpha = source[3] as u32;
        for channel in 0..3 {
            target[channel] = ((source[channel] as u32 * alpha + 255 * (255 - alpha)) / 255) as u8;
        }
    }
    rgb
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    start.contains("<svg")
}

/// Renders SVG without external resources and without text.
fn render_svg(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use resvg::{tiny_skia, usvg};

    if bytes.len() > MAX_SVG_BYTES {
        return Err("SVG too large".into());
    }

    // Load no files and no embedded images.
    let options = usvg::Options {
        resources_dir: None,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(bytes, &options).map_err(|error| error.to_string())?;

    let size = tree.size();
    let scale = ICON_SIZE as f32 / size.width().max(size.height());
    if !scale.is_finite() || scale <= 0.0 {
        return Err("invalid SVG size".into());
    }
    let mut pixmap = tiny_skia::Pixmap::new(ICON_SIZE, ICON_SIZE).ok_or("Pixmap")?;
    let offset_x = (ICON_SIZE as f32 - size.width() * scale) / 2.0;
    let offset_y = (ICON_SIZE as f32 - size.height() * scale) / 2.0;
    let transform =
        tiny_skia::Transform::from_scale(scale, scale).post_translate(offset_x, offset_y);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    pixmap.encode_png().map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255]));
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn dimensions(bytes: &[u8]) -> (u32, u32) {
        let image = image::load_from_memory(bytes).unwrap();
        (image.width(), image.height())
    }

    #[test]
    fn preview_image_is_shrunk() {
        let out = process_og(&png(1200, 630)).unwrap();
        assert_eq!(&out[..2], &[0xFF, 0xD8], "JPEG");
        assert_eq!(dimensions(&out), (600, 315));
        // Small images are only cropped, tiny ones rejected.
        assert_eq!(dimensions(&process_og(&png(300, 200)).unwrap()), (300, 157));
        assert_eq!(
            dimensions(&process_og(&png(1200, 640)).unwrap()),
            (600, 320)
        );
        // Very tall and very wide images: cropped to the card format
        assert_eq!(
            dimensions(&process_og(&png(1600, 10_000)).unwrap()),
            (600, 314)
        );
        assert_eq!(
            dimensions(&process_og(&png(4000, 300)).unwrap()),
            (573, 300)
        );
        assert!(process_og(&png(1, 1)).is_err());
    }

    #[test]
    fn favicon_is_fitted() {
        let out = process_icon(&png(180, 90)).unwrap();
        assert_eq!(&out[..4], b"\x89PNG");
        assert_eq!(dimensions(&out), (64, 32));
        assert_eq!(dimensions(&process_icon(&png(16, 16)).unwrap()), (16, 16));
    }

    #[test]
    fn svg_favicon_is_rendered() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">
            <rect width="10" height="10" fill="red"/>
            <image href="file:///etc/passwd" width="10" height="10"/></svg>"#;
        let out = process_icon(svg).unwrap();
        assert_eq!(dimensions(&out), (64, 64));
    }

    #[test]
    fn not_an_image() {
        assert!(process_og(b"<html>not an image</html>").is_err());
        assert!(process_icon(b"\x00\x01\x02").is_err());
    }
}
