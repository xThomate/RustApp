//! Voice messages: recording, the Ogg Opus files WhatsApp uses, and playing
//! them inside the program at different speeds.

use super::Event;
use super::sound::{self, RATE};
use anyhow::{Context, Result, bail};
use ogg::{PacketReader, PacketWriteEndInfo, PacketWriter};
use opus::{Application, Bitrate, Channels, Decoder, Encoder};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

pub const MIME: &str = "audio/ogg; codecs=opus";
/// Bars WhatsApp draws for a voice message.
const BARS: usize = 64;
/// 20 ms, the usual Opus frame.
const FRAME: usize = RATE / 50;
/// Opus files always count time in 48 kHz samples.
const TICKS: u64 = 48_000 / RATE as u64;
const MAX_RECORDING: usize = RATE * 60 * 30;
const MAX_PLAYING: usize = RATE * 60 * 60 * 3;

#[derive(Debug, Clone, PartialEq)]
pub struct Playing {
    pub chat: String,
    pub id: String,
    /// Seconds into the message, as it was recorded.
    pub at: f32,
    pub total: f32,
}

type Tx = UnboundedSender<Event>;

/// The one recording and the one playback that can run at a time.
#[derive(Clone)]
pub struct Voice {
    tx: Tx,
    recording: Arc<Mutex<Option<Recording>>>,
    playback: Arc<Mutex<Option<JoinHandle<()>>>>,
}

struct Recording {
    samples: Arc<Mutex<Vec<i16>>>,
    task: JoinHandle<()>,
}

impl Voice {
    pub fn new(tx: Tx) -> Self {
        Self {
            tx,
            recording: Default::default(),
            playback: Default::default(),
        }
    }

    pub fn record(&self) -> Result<()> {
        self.stop();
        self.cancel();
        let (program, mut input) = sound::microphone()?;
        let samples = Arc::new(Mutex::new(Vec::new()));
        let (out, tx) = (samples.clone(), self.tx.clone());
        let task = tokio::spawn(async move {
            // Dropped with the task, which stops the microphone.
            let _program = program;
            let mut bytes = vec![0u8; RATE / 10 * 2];
            while input.read_exact(&mut bytes).await.is_ok() {
                let part = sound::samples(&bytes);
                let level = loudness(&part);
                let length = {
                    let mut all = lock(&out);
                    all.extend(part);
                    all.len()
                };
                let _ = tx.send(Event::Recording(Some((length as f32 / RATE as f32, level))));
                if length > MAX_RECORDING {
                    break;
                }
            }
        });
        *lock(&self.recording) = Some(Recording { samples, task });
        let _ = self.tx.send(Event::Recording(Some((0.0, 0.0))));
        Ok(())
    }

    /// Stop recording and throw it away.
    pub fn cancel(&self) {
        drop(self.finish());
    }

    /// Stop recording and return what was said.
    pub fn finish(&self) -> Option<Vec<i16>> {
        let r = lock(&self.recording).take()?;
        r.task.abort();
        let _ = self.tx.send(Event::Recording(None));
        Some(std::mem::take(&mut *lock(&r.samples)))
    }

    pub fn play(&self, chat: String, id: String, path: PathBuf, from: f32, speed: f32) {
        self.stop();
        let tx = self.tx.clone();
        let task = tokio::spawn(async move {
            let key = (chat, id);
            match play(&tx, &key, path, from, speed).await {
                Ok(()) => {
                    let _ = tx.send(Event::Played(key.0, key.1));
                }
                Err(e) => {
                    let _ = tx.send(Event::Playing(None));
                    let _ = tx.send(Event::Error(format!("Could not play this: {e:#}")));
                }
            }
        });
        *lock(&self.playback) = Some(task);
    }

    pub fn stop(&self) {
        if let Some(t) = lock(&self.playback).take() {
            t.abort();
            let _ = self.tx.send(Event::Playing(None));
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

async fn play(
    tx: &Tx,
    (chat, id): &(String, String),
    path: PathBuf,
    from: f32,
    speed: f32,
) -> Result<()> {
    let bytes = tokio::fs::read(path).await?;
    let (total, pcm) = tokio::task::spawn_blocking(move || {
        let all = decode(&bytes)?;
        let skip = ((from.max(0.0) * RATE as f32) as usize).min(all.len());
        anyhow::Ok((all.len() as f32 / RATE as f32, stretch(&all[skip..], speed)))
    })
    .await??;
    let (mut program, mut out) = sound::player("music")?;
    let start = tokio::time::Instant::now();
    let mut written = 0.0;
    for part in pcm.chunks(RATE / 10) {
        out.write_all(&sound::raw(part)).await?;
        written += part.len() as f32 / RATE as f32;
        // Stay only a little ahead of the speaker, so the position is true.
        let due = Duration::from_secs_f32((written - 0.3).max(0.0));
        tokio::time::sleep_until(start + due).await;
        let _ = tx.send(Event::Playing(Some(Playing {
            chat: chat.clone(),
            id: id.clone(),
            at: (from + start.elapsed().as_secs_f32() * speed).min(total),
            total,
        })));
    }
    out.shutdown().await?;
    drop(out);
    let _ = tokio::time::timeout(Duration::from_secs(3), program.wait()).await;
    Ok(())
}

/// 0 to 1, spread so that quiet speech is still visible.
fn loudness(s: &[i16]) -> f32 {
    let sum: f32 = s.iter().map(|v| f32::from(*v).abs()).sum();
    (sum / s.len().max(1) as f32 / 6000.0).sqrt().min(1.0)
}

/// Heights from 0 to 100, as they travel with the message.
pub fn waveform(s: &[i16]) -> Vec<u8> {
    let step = s.len().div_ceil(BARS).max(1);
    let mut levels: Vec<f32> = s.chunks(step).map(loudness).collect();
    levels.resize(BARS, 0.0);
    let top = levels.iter().copied().fold(0.05, f32::max);
    levels.iter().map(|l| (l / top * 100.0) as u8).collect()
}

pub fn seconds(s: &[i16]) -> u32 {
    (s.len().div_ceil(RATE)) as u32
}

pub fn encode(s: &[i16]) -> Result<Vec<u8>> {
    if s.is_empty() {
        bail!("nothing was recorded");
    }
    let mut enc = Encoder::new(RATE as u32, Channels::Mono, Application::Voip)?;
    enc.set_bitrate(Bitrate::Bits(24_000))?;
    let skip = enc.get_lookahead()? as u64 * TICKS;
    let mut head = b"OpusHead\x01\x01".to_vec();
    head.extend((skip as u16).to_le_bytes());
    head.extend((RATE as u32).to_le_bytes());
    head.extend([0, 0, 0]);
    let mut tags = b"OpusTags".to_vec();
    tags.extend(4u32.to_le_bytes());
    tags.extend(b"opus");
    tags.extend(0u32.to_le_bytes());

    let mut out = Vec::new();
    let mut w = PacketWriter::new(&mut out);
    let serial = 1;
    w.write_packet(head, serial, PacketWriteEndInfo::EndPage, 0)?;
    w.write_packet(tags, serial, PacketWriteEndInfo::EndPage, 0)?;
    // The encoder holds the end back, so push it out with silence.
    let length = s.len() + skip as usize / TICKS as usize;
    let frames = length.div_ceil(FRAME);
    let mut frame = vec![0i16; FRAME];
    for i in 0..frames {
        let part = s.get(i * FRAME..).unwrap_or(&[]);
        let n = part.len().min(FRAME);
        frame[..n].copy_from_slice(&part[..n]);
        frame[n..].fill(0);
        let packet = enc.encode_vec(&frame, 1500)?;
        let (end, at) = if i + 1 == frames {
            (PacketWriteEndInfo::EndStream, length)
        } else if i % 50 == 49 {
            (PacketWriteEndInfo::EndPage, (i + 1) * FRAME)
        } else {
            (PacketWriteEndInfo::NormalPacket, (i + 1) * FRAME)
        };
        w.write_packet(packet, serial, end, at as u64 * TICKS)?;
    }
    Ok(out)
}

pub fn decode(bytes: &[u8]) -> Result<Vec<i16>> {
    let mut reader = PacketReader::new(Cursor::new(bytes));
    let head = reader.read_packet()?.context("empty file")?;
    if !head.data.starts_with(b"OpusHead") || head.data.len() < 19 {
        bail!("not a voice message");
    }
    let skip = u64::from(u16::from_le_bytes([head.data[10], head.data[11]])) / TICKS;
    let mut dec = Decoder::new(RATE as u32, Channels::Mono)?;
    let mut out = Vec::new();
    // The longest frame Opus allows is 120 ms.
    let mut frame = vec![0i16; RATE * 120 / 1000];
    let mut end = u64::MAX;
    reader.read_packet()?;
    // Damaged files play up to the damage.
    while let Ok(Some(p)) = reader.read_packet() {
        if let Ok(n) = dec.decode(&p.data, &mut frame, false) {
            out.extend_from_slice(&frame[..n]);
        }
        if p.last_in_stream() {
            end = p.absgp_page() / TICKS;
        }
        if out.len() > MAX_PLAYING {
            break;
        }
    }
    out.truncate(usize::try_from(end).unwrap_or(usize::MAX));
    out.drain(..(skip as usize).min(out.len()));
    if out.is_empty() {
        bail!("no sound in this file");
    }
    Ok(out)
}

/// Change the speed but not the pitch: overlap short pieces, each taken from
/// where it best continues the one before.
pub fn stretch(s: &[i16], speed: f32) -> Vec<i16> {
    const PIECE: usize = RATE * 40 / 1000;
    const HALF: usize = PIECE / 2;
    const SEEK: usize = RATE * 8 / 1000;
    if (speed - 1.0).abs() < 0.01 || s.len() < PIECE * 3 {
        return s.to_vec();
    }
    let mut out: Vec<i16> = s[..HALF].to_vec();
    // Where the previous piece would have gone on.
    let mut next = HALF;
    let mut n = 1;
    loop {
        let ideal = (n as f32 * HALF as f32 * speed) as usize;
        if ideal.max(next) + SEEK + PIECE >= s.len() {
            break;
        }
        let wanted = &s[next..next + HALF];
        let from = ideal.saturating_sub(SEEK);
        let best = (from..=ideal + SEEK)
            .step_by(2)
            .max_by_key(|at| {
                // Every fourth sample is enough to find the period of a voice.
                (0..HALF)
                    .step_by(4)
                    .map(|i| i64::from(wanted[i]) * i64::from(s[at + i]))
                    .sum::<i64>()
            })
            .unwrap_or(ideal);
        for i in 0..HALF {
            let k = i as f32 / HALF as f32;
            let mixed = f32::from(wanted[i]) * (1.0 - k) + f32::from(s[best + i]) * k;
            out.push(mixed as i16);
        }
        next = best + HALF;
        n += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn hum(seconds: f32, freq: f32) -> Vec<i16> {
        (0..(RATE as f32 * seconds) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                ((t * freq * std::f32::consts::TAU).sin() * 9000.0) as i16
            })
            .collect()
    }

    /// Full waves per second.
    fn pitch(s: &[i16]) -> f32 {
        let ups = s.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        ups as f32 / (s.len() as f32 / RATE as f32)
    }

    #[test]
    fn a_recording_survives_the_file_format() {
        let s = hum(2.35, 220.0);
        let file = encode(&s).unwrap();
        assert!(file.len() < 20_000);
        let back = decode(&file).unwrap();
        assert_eq!(back.len(), s.len());
        assert!((pitch(&back) - 220.0).abs() < 4.0);
        assert!(encode(&[]).is_err());
    }

    #[test]
    fn faster_is_shorter_but_not_higher() {
        let s = hum(3.0, 200.0);
        for speed in [1.5, 2.0] {
            let fast = stretch(&s, speed);
            let ratio = s.len() as f32 / fast.len() as f32;
            assert!((ratio - speed).abs() < 0.12, "{ratio}");
            assert!((pitch(&fast) - 200.0).abs() < 8.0, "{}", pitch(&fast));
        }
    }

    #[test]
    fn waveform_follows_the_volume() {
        let mut s = vec![0; RATE];
        s.extend(hum(1.0, 300.0));
        let w = waveform(&s);
        assert_eq!(w.len(), 64);
        assert!(w[5] == 0 && w[60] > 80 && w.iter().all(|b| *b <= 100));
        assert_eq!(waveform(&[1, 2]).len(), 64);
    }

    #[test]
    fn damaged_files_are_refused_quietly() {
        assert!(decode(b"").is_err());
        assert!(decode(b"OggS nonsense").is_err());
        let mut file = encode(&hum(1.0, 200.0)).unwrap();
        file.truncate(file.len() / 2);
        let _ = decode(&file);
    }

    /// Plays a message on one side and records it on the other.
    #[tokio::test]
    #[ignore = "needs a private sound server"]
    async fn what_is_played_is_heard_and_recorded() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let v = Voice::new(tx);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.ogg");
        std::fs::write(&path, encode(&hum(3.0, 300.0)).unwrap()).unwrap();
        // Recording stops playback, so the player is a second one.
        let (other, _keep) = tokio::sync::mpsc::unbounded_channel();
        v.record().unwrap();
        let player = Voice::new(other);
        player.play("c".into(), "i".into(), path.clone(), 1.0, 1.0);
        tokio::time::sleep(Duration::from_secs(4)).await;
        let heard = v.finish().unwrap();
        assert!(v.finish().is_none());
        let loud = heard.iter().filter(|s| s.unsigned_abs() > 3000).count();
        // About two seconds of a wave that is mostly above the limit.
        assert!((RATE..RATE * 5 / 2).contains(&loud), "{loud}");
        let mut steps = 0;
        while let Ok(e) = rx.try_recv() {
            steps += usize::from(matches!(e, Event::Recording(Some(_))));
        }
        assert!(steps > 20);
        v.play("c".into(), "i".into(), path, 0.0, 2.0);
        let mut last = 0.0;
        loop {
            match rx.recv().await.unwrap() {
                Event::Playing(Some(p)) => {
                    assert!(p.at >= last && p.at <= p.total);
                    last = p.at;
                }
                Event::Played(..) => break,
                e => assert!(!matches!(e, Event::Error(_)), "{e:?}"),
            }
        }
        assert!(last > 2.0, "{last}");
    }
}
