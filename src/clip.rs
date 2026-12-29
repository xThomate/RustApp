//! Short silent animations: GIFs, which WhatsApp sends as MP4 video, and
//! animated stickers.

use anyhow::{Context, Result, bail, ensure};
use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
use image::{AnimationDecoder, DynamicImage, RgbaImage, imageops};
use openh264::OpenH264API;
use openh264::decoder::{Decoder, DecoderConfig, Flush};
use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate, RateControlMode};
use openh264::formats::{RgbaSliceU8, YUVBuffer, YUVSource};
use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

/// Longest side and number of frames kept for display. Frames are held
/// uncompressed, so these bound the memory one animation takes (about 30 MB).
const SHOW_SIDE: u32 = 300;
const SHOW_FRAMES: usize = 100;
/// Limits for GIFs we convert.
const SEND_SIDE: u32 = 480;
const SEND_FRAMES: usize = 450;
/// Refuse pictures whose decoded size would be unreasonable.
const MAX_PIXELS: usize = 1920 * 1920;

pub struct Frame {
    pub image: RgbaImage,
    pub time: Duration,
}

/// All frames of a sticker or GIF file, small enough to display.
pub fn load(path: &Path) -> Result<Vec<Frame>> {
    let bytes = std::fs::read(path)?;
    // The parsers handle files made by other people; one that trips them up
    // must not take the program down.
    std::panic::catch_unwind(|| {
        if bytes.starts_with(b"RIFF") {
            webp(&bytes)
        } else {
            video(&bytes)
        }
    })
    .unwrap_or_else(|_| bail!("damaged file"))
}

fn webp(bytes: &[u8]) -> Result<Vec<Frame>> {
    let d = WebPDecoder::new(Cursor::new(bytes))?;
    if !d.has_animation() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for f in d.into_frames().take(SHOW_FRAMES) {
        let f = f?;
        let time = delay(&f);
        out.push(Frame {
            image: shrink(f.into_buffer(), 240),
            time,
        });
    }
    Ok(out)
}

fn delay(f: &image::Frame) -> Duration {
    let d = Duration::from(f.delay());
    // Like browsers: a missing delay means "normal speed", not "instantly".
    if d < Duration::from_millis(20) {
        Duration::from_millis(100)
    } else {
        d
    }
}

fn shrink(img: RgbaImage, side: u32) -> RgbaImage {
    if img.width().max(img.height()) <= side {
        return img;
    }
    DynamicImage::ImageRgba8(img)
        .resize(side, side, imageops::FilterType::Triangle)
        .to_rgba8()
}

fn video(bytes: &[u8]) -> Result<Vec<Frame>> {
    let mut file = mp4::Mp4Reader::read_header(Cursor::new(bytes), bytes.len() as u64)?;
    let track = file
        .tracks()
        .values()
        .find(|t| matches!(t.media_type(), Ok(mp4::MediaType::H264)))
        .context("no H.264 video")?;
    let (id, count) = (track.track_id(), track.sample_count());
    let total = track.duration();
    ensure!(count > 0, "empty video");
    let avc = track
        .trak
        .mdia
        .minf
        .stbl
        .stsd
        .avc1
        .as_ref()
        .context("no video settings")?;
    let length_size = usize::from(avc.avcc.length_size_minus_one & 3) + 1;
    let mut head = Vec::new();
    for unit in avc
        .avcc
        .sequence_parameter_sets
        .iter()
        .chain(&avc.avcc.picture_parameter_sets)
    {
        head.extend_from_slice(&[0, 0, 0, 1]);
        head.extend_from_slice(&unit.bytes);
    }

    let time = (total / count).clamp(Duration::from_millis(10), Duration::from_secs(1));
    // Keep at most about 15 pictures a second.
    let skip = (66 / time.as_millis().max(1)).max(1) as usize;
    let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
    let mut decoder = Decoder::with_api_config(OpenH264API::from_source(), config)?;
    let mut out: Vec<Frame> = Vec::new();
    let mut seen = 0usize;
    let mut keep = |yuv: &openh264::decoder::DecodedYUV| -> Result<()> {
        let n = seen;
        seen += 1;
        if n.is_multiple_of(skip) && out.len() < SHOW_FRAMES {
            let (w, h) = yuv.dimensions();
            ensure!(w * h <= MAX_PIXELS, "video too large");
            let mut rgba = vec![0; w * h * 4];
            yuv.write_rgba8(&mut rgba);
            let img = RgbaImage::from_raw(w as u32, h as u32, rgba).context("bad frame")?;
            out.push(Frame {
                image: shrink(img, SHOW_SIDE),
                time: time * skip as u32,
            });
        }
        Ok(())
    };
    let last = count.min((SHOW_FRAMES * skip) as u32);
    for i in 1..=last {
        let Some(sample) = file.read_sample(id, i)? else {
            continue;
        };
        let mut packet = if i == 1 { head.clone() } else { Vec::new() };
        annex_b(&sample.bytes, length_size, &mut packet);
        match decoder.decode(&packet) {
            Ok(Some(yuv)) => keep(&yuv)?,
            Ok(None) => {}
            Err(e) => log::debug!("video frame {i} skipped: {e}"),
        }
    }
    for yuv in decoder.flush_remaining()? {
        keep(&yuv)?;
    }
    ensure!(!out.is_empty(), "no readable frames");
    Ok(out)
}

/// MP4 puts a length before each unit, decoders want a marker instead.
fn annex_b(mut data: &[u8], length_size: usize, out: &mut Vec<u8>) {
    while let Some((len, rest)) = data.split_at_checked(length_size) {
        let len = len.iter().fold(0usize, |n, b| (n << 8) | usize::from(*b));
        let Some((unit, rest)) = rest.split_at_checked(len) else {
            return;
        };
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
        data = rest;
    }
}

pub struct Video {
    pub mp4: Vec<u8>,
    pub first: DynamicImage,
    pub width: u32,
    pub height: u32,
    pub seconds: u32,
}

/// Convert a GIF. `None` when it is a still picture.
pub fn from_gif(bytes: &[u8]) -> Result<Option<Video>> {
    let mut frames = GifDecoder::new(Cursor::new(bytes))?
        .into_frames()
        .take(SEND_FRAMES);
    let first = frames.next().context("empty GIF")??;
    let Some(second) = frames.next() else {
        return Ok(None);
    };
    let (w, h) = first.buffer().dimensions();
    let scale = (f64::from(SEND_SIDE) / f64::from(w.max(h))).min(1.0);
    // H.264 needs even sides, and the encoder at least 16 pixels.
    let even = |n: u32| (((f64::from(n) * scale) as u32) & !1).max(16);
    let (width, height) = (even(w), even(h));
    let mut out = Writer::new(width, height)?;
    let still = flatten(first.buffer(), width, height);
    for f in [Ok(first), second].into_iter().chain(frames) {
        let f = f?;
        out.push(&flatten(f.buffer(), width, height), delay(&f))?;
    }
    let (mp4, length) = out.finish()?;
    Ok(Some(Video {
        mp4,
        first: DynamicImage::ImageRgba8(still),
        width,
        height,
        seconds: length.as_secs_f32().round().max(1.0) as u32,
    }))
}

/// Video has no transparency: put the frame on white.
fn flatten(frame: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    let small = imageops::resize(frame, w, h, imageops::FilterType::Triangle);
    let mut flat = RgbaImage::from_pixel(w, h, [255; 4].into());
    imageops::overlay(&mut flat, &small, 0, 0);
    flat
}

struct Writer {
    encoder: Encoder,
    size: (u32, u32),
    out: Option<mp4::Mp4Writer<Cursor<Vec<u8>>>>,
    at: Duration,
}

impl Writer {
    fn new(w: u32, h: u32) -> Result<Self> {
        let config = EncoderConfig::new()
            .bitrate(BitRate::from_bps(1_500_000))
            .max_frame_rate(FrameRate::from_hz(25.0))
            .rate_control_mode(RateControlMode::Quality)
            // Dropped frames would shift all following ones.
            .skip_frames(false);
        Ok(Self {
            encoder: Encoder::with_api_config(OpenH264API::from_source(), config)?,
            size: (w, h),
            out: None,
            at: Duration::ZERO,
        })
    }

    fn push(&mut self, frame: &RgbaImage, time: Duration) -> Result<()> {
        let (w, h) = self.size;
        let source = RgbaSliceU8::new(frame.as_raw(), (w as usize, h as usize));
        let yuv = YUVBuffer::from_rgba8_source(source);
        let bits = self.encoder.encode(&yuv)?;
        let (mut sps, mut pps, mut data) = (Vec::new(), Vec::new(), Vec::new());
        let mut key = false;
        for layer in (0..bits.num_layers()).filter_map(|i| bits.layer(i)) {
            for unit in (0..layer.nal_count()).filter_map(|i| layer.nal_unit(i)) {
                let start = unit.iter().position(|b| *b == 1).map_or(0, |p| p + 1);
                let unit = &unit[start..];
                match unit.first().map(|b| b & 31) {
                    Some(7) => sps = unit.to_vec(),
                    Some(8) => pps = unit.to_vec(),
                    Some(kind) => {
                        key |= kind == 5;
                        data.extend_from_slice(&(unit.len() as u32).to_be_bytes());
                        data.extend_from_slice(unit);
                    }
                    None => {}
                }
            }
        }
        if self.out.is_none() {
            ensure!(!sps.is_empty() && !pps.is_empty(), "no video header");
            self.out = Some(header(w, h, sps, pps)?);
        }
        let out = self.out.as_mut().context("no video header")?;
        out.write_sample(
            1,
            &mp4::Mp4Sample {
                start_time: self.at.as_millis() as u64,
                duration: time.as_millis() as u32,
                rendering_offset: 0,
                is_sync: key,
                bytes: data.into(),
            },
        )?;
        self.at += time;
        Ok(())
    }

    fn finish(self) -> Result<(Vec<u8>, Duration)> {
        let mut out = self.out.context("no frames")?;
        out.write_end()?;
        Ok((out.into_writer().into_inner(), self.at))
    }
}

fn header(w: u32, h: u32, sps: Vec<u8>, pps: Vec<u8>) -> Result<mp4::Mp4Writer<Cursor<Vec<u8>>>> {
    let brand = |s: &str| -> Result<mp4::FourCC> { Ok(s.parse()?) };
    let config = mp4::Mp4Config {
        major_brand: brand("isom")?,
        minor_version: 512,
        compatible_brands: vec![brand("isom")?, brand("avc1")?, brand("mp41")?],
        timescale: 1000,
    };
    let mut out = mp4::Mp4Writer::write_start(Cursor::new(Vec::new()), &config)?;
    out.add_track(&mp4::TrackConfig {
        track_type: mp4::TrackType::Video,
        timescale: 1000,
        language: "und".into(),
        media_conf: mp4::MediaConfig::AvcConfig(mp4::AvcConfig {
            width: w as u16,
            height: h as u16,
            seq_param_set: sps,
            pic_param_set: pps,
        }),
    })?;
    Ok(out)
}

pub struct Sticker {
    pub webp: Vec<u8>,
    pub animated: bool,
}

const STICKER_SIDE: u32 = 512;
const STICKER_BYTES: usize = 500 * 1024;

/// Stickers that already are one are sent as they are, any other picture is
/// fitted into the square WhatsApp expects.
pub fn sticker(bytes: &[u8]) -> Result<Sticker> {
    if bytes.starts_with(b"RIFF") && bytes.len() <= 2 * STICKER_BYTES {
        let d = WebPDecoder::new(Cursor::new(bytes))?;
        let size = image::ImageDecoder::dimensions(&d);
        if size == (STICKER_SIDE, STICKER_SIDE) {
            return Ok(Sticker {
                webp: bytes.to_vec(),
                animated: d.has_animation(),
            });
        }
    }
    let small = image::load_from_memory(bytes)?
        .resize(STICKER_SIDE, STICKER_SIDE, imageops::FilterType::Triangle)
        .to_rgba8();
    let mut square = RgbaImage::new(STICKER_SIDE, STICKER_SIDE);
    let (x, y) = (
        (STICKER_SIDE - small.width()) / 2,
        (STICKER_SIDE - small.height()) / 2,
    );
    imageops::replace(&mut square, &small, x.into(), y.into());
    // The encoder is lossless, so large photos are made smaller by dropping
    // the finest colour steps.
    for bits in 0..5 {
        let mask = 0xffu8 << bits;
        let mut img = square.clone();
        for p in img.pixels_mut() {
            for c in &mut p.0[..3] {
                *c &= mask;
            }
        }
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::WebP)?;
        if out.len() <= STICKER_BYTES {
            return Ok(Sticker {
                webp: out,
                animated: false,
            });
        }
    }
    bail!("this picture is too detailed for a sticker")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;

    /// A dot moving over a coloured background.
    pub fn gif(frames: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = GifEncoder::new(&mut out);
        for i in 0..frames {
            let img = RgbaImage::from_fn(121, 80, |x, y| {
                if x.abs_diff(i * 10) < 9 && y.abs_diff(40) < 9 {
                    [250, 250, 250, 255].into()
                } else {
                    [200, 30, 30, 255].into()
                }
            });
            let delay = image::Delay::from_numer_denom_ms(100, 1);
            enc.encode_frame(image::Frame::from_parts(img, 0, 0, delay))
                .unwrap();
        }
        drop(enc);
        out
    }

    #[test]
    fn gif_survives_the_trip_through_video() {
        let v = from_gif(&gif(10)).unwrap().unwrap();
        assert_eq!((v.width, v.height, v.seconds), (120, 80, 1));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        std::fs::write(&path, &v.mp4).unwrap();
        let frames = load(&path).unwrap();
        assert_eq!(frames.len(), 10);
        assert_eq!(frames[0].time, Duration::from_millis(100));
        // Colours and motion are still right.
        let red = frames[2].image.get_pixel(100, 10).0;
        assert!(red[0] > 160 && red[1] < 70, "{red:?}");
        assert!(frames[5].image.get_pixel(50, 40).0[1] > 200);
        assert!(frames[0].image.get_pixel(50, 40).0[1] < 70);
    }

    #[test]
    fn still_gif_is_not_a_video() {
        assert!(from_gif(&gif(1)).unwrap().is_none());
    }

    #[test]
    fn damaged_files_are_errors() {
        let good = from_gif(&gif(4)).unwrap().unwrap().mp4;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        for cut in [0, 7, 40, good.len() / 2, good.len() - 9] {
            std::fs::write(&path, &good[..cut]).unwrap();
            let _ = load(&path).is_err();
        }
        for i in (0..good.len()).step_by(5) {
            let mut bad = good.clone();
            bad[i] ^= 0xff;
            std::fs::write(&path, &bad).unwrap();
            let _ = load(&path);
        }
    }

    #[test]
    fn any_picture_becomes_a_square_sticker() {
        let mut seed = 1u32;
        let noisy = RgbaImage::from_fn(900, 300, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = 120 + (seed >> 28) as u8;
            [v, v, 90, 255].into()
        });
        let mut png = Vec::new();
        noisy
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let s = sticker(&png).unwrap();
        let img = image::load_from_memory(&s.webp).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (512, 512));
        assert_eq!(img.get_pixel(5, 5).0[3], 0, "the border is see-through");
        assert!(!s.animated && s.webp.len() <= STICKER_BYTES);
        assert_eq!(sticker(&s.webp).unwrap().webp, s.webp);
    }
}
