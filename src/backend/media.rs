//! Preparing outgoing files and storing downloaded ones.

use crate::model::Kind;
use anyhow::{Context, Result};
use image::{DynamicImage, ImageDecoder, ImageReader, imageops};
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// WhatsApp's own limits are 16 MB for media and 2 GB for documents; files are
/// held in memory while they are encrypted, so stay well below the latter.
pub const MAX_UPLOAD: u64 = 200 * 1024 * 1024;
pub const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const MAX_SIDE: u32 = 2560;
const THUMB_SIDE: u32 = 72;

pub struct Photo {
    pub jpeg: Vec<u8>,
    pub thumb: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Re-encode a picture as JPEG. This drops metadata such as GPS position.
pub fn photo(bytes: &[u8]) -> Result<Photo> {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let turn = decoder.orientation()?;
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(turn);
    if img.width().max(img.height()) > MAX_SIDE {
        img = img.resize(MAX_SIDE, MAX_SIDE, imageops::FilterType::Triangle);
    }
    // JPEG has no transparency: put the picture on white, not black.
    let rgba = img.to_rgba8();
    let mut flat = image::RgbaImage::from_pixel(img.width(), img.height(), [255; 4].into());
    imageops::overlay(&mut flat, &rgba, 0, 0);
    let img = DynamicImage::ImageRgba8(flat);
    Ok(Photo {
        width: img.width(),
        height: img.height(),
        thumb: thumb(&img)?,
        jpeg: jpeg(&img, 85)?,
    })
}

pub fn thumb(img: &DynamicImage) -> Result<Vec<u8>> {
    jpeg(&img.thumbnail(THUMB_SIDE, THUMB_SIDE), 60)
}

fn jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&img.to_rgb8())?;
    Ok(out)
}

/// A profile picture cut to a circle, at twice the size it is drawn.
pub fn avatar(bytes: &[u8]) -> Result<Vec<u8>> {
    const SIDE: u32 = 96;
    let mut img = image::load_from_memory(bytes)?
        .resize_to_fill(SIDE, SIDE, imageops::FilterType::Triangle)
        .to_rgba8();
    let r = SIDE as f32 / 2.0;
    for (x, y, p) in img.enumerate_pixels_mut() {
        let d = (x as f32 + 0.5 - r).hypot(y as f32 + 0.5 - r);
        // One pixel of falloff keeps the edge smooth.
        p.0[3] = (f32::from(p.0[3]) * (r - d + 0.5).clamp(0.0, 1.0)) as u8;
    }
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)?;
    Ok(out)
}

/// How to send a file, judged by its extension. Unknown types are documents.
pub fn classify(path: &Path) -> (Kind, &'static str) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "webp" => (Kind::Image, "image/jpeg"),
        "gif" => (Kind::Gif, "video/mp4"),
        "mp4" => (Kind::Video, "video/mp4"),
        "mp3" => (Kind::Audio, "audio/mpeg"),
        "m4a" => (Kind::Audio, "audio/mp4"),
        "ogg" | "opus" => (Kind::Audio, "audio/ogg; codecs=opus"),
        "pdf" => (Kind::Document, "application/pdf"),
        "txt" => (Kind::Document, "text/plain"),
        "zip" => (Kind::Document, "application/zip"),
        _ => (Kind::Document, "application/octet-stream"),
    }
}

/// Where a message's file lives. Ids come from other people, so anything that
/// could leave the folder is replaced, and the chat keeps equal ids apart.
pub fn file_path(dir: &Path, chat: &str, id: &str, ext: &str) -> PathBuf {
    let clean = |s: &str| -> String {
        s.chars()
            .take(80)
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect()
    };
    dir.join(format!("{}-{}.{ext}", clean(chat), clean(id)))
}

/// Write to a temporary file first, so a crash never leaves half a file.
pub fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = path.parent().context("no parent folder")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_shrinks_and_flattens_transparency() {
        let clear = DynamicImage::ImageRgba8(image::RgbaImage::new(4000, 1000));
        let mut png = Vec::new();
        clear
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let p = photo(&png).unwrap();
        assert_eq!((p.width, p.height), (2560, 640));
        let out = image::load_from_memory(&p.jpeg).unwrap().to_rgb8();
        assert!(out.get_pixel(5, 5).0.iter().all(|c| *c > 250));
        assert!(p.thumb.len() < 5000);
    }

    #[test]
    fn avatar_is_round() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::new(200, 120));
        let png = avatar(&jpeg(&img, 80).unwrap()).unwrap();
        let out = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(out.dimensions(), (96, 96));
        assert_eq!(
            (out.get_pixel(0, 0).0[3], out.get_pixel(48, 48).0[3]),
            (0, 255)
        );
    }

    #[test]
    fn broken_photo_is_an_error() {
        assert!(photo(b"not an image").is_err());
    }

    #[test]
    fn hostile_ids_stay_in_the_folder() {
        let p = file_path(Path::new("/m"), "a@g.us", "../../etc/passwd", "jpg");
        assert_eq!(p, Path::new("/m/a_g_us-______etc_passwd.jpg"));
    }
}
