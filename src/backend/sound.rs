//! Microphone, speaker and ringing, through the PulseAudio tools that every
//! Ubuntu desktop has. They follow the devices chosen in the system settings.

use anyhow::{Context, Result};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use whatsapp_rust::async_channel::{Receiver, Sender};

pub const RATE: usize = 16_000;
/// What the call engine works with: 60 ms at a time.
const FRAME: usize = RATE * 60 / 1000;

fn tool(name: &str) -> Command {
    let mut c = Command::new(name);
    c.args(["--raw", "--format=s16le", "--rate=16000", "--channels=1"])
        .args(["--latency-msec=60", "--client-name=RustApp"])
        .stderr(Stdio::null())
        .kill_on_drop(true);
    c
}

/// Running sound programs; dropping this stops them.
pub struct Sound {
    _programs: Vec<Child>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Sound {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// Connect a call to the microphone and the speaker.
pub fn talk(mic: Sender<Vec<i16>>, speaker: Receiver<Vec<i16>>) -> Result<Sound> {
    let (record, mut from_mic) = microphone()?;
    let (play, mut to_speaker) = player("phone")?;
    let listen = tokio::spawn(async move {
        let mut bytes = vec![0u8; FRAME * 2];
        while from_mic.read_exact(&mut bytes).await.is_ok() {
            // When the call cannot keep up, old sound is worthless.
            let _ = mic.try_send(samples(&bytes));
        }
    });
    let speak = tokio::spawn(async move {
        while let Ok(frame) = speaker.recv().await {
            if to_speaker.write_all(&raw(&frame)).await.is_err() {
                break;
            }
        }
    });
    Ok(Sound {
        _programs: vec![record, play],
        tasks: vec![listen, speak],
    })
}

/// Ring until dropped: loud for a call to us, softly while calling out.
pub fn ring(incoming: bool) -> Result<Sound> {
    let (play, mut out) = player("phone")?;
    let tone = raw(&tone(incoming));
    let task = tokio::spawn(async move { while out.write_all(&tone).await.is_ok() {} });
    Ok(Sound {
        _programs: vec![play],
        tasks: vec![task],
    })
}

pub fn microphone() -> Result<(Child, tokio::process::ChildStdout)> {
    let mut c = tool("parec")
        .arg("--property=media.role=phone")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .context("could not start the microphone (is pulseaudio-utils installed?)")?;
    let output = c.stdout.take().context("no microphone data")?;
    Ok((c, output))
}

pub fn player(role: &str) -> Result<(Child, tokio::process::ChildStdin)> {
    let mut c = tool("pacat")
        .arg("--playback")
        .arg(format!("--property=media.role={role}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .context("could not start the speaker (is pulseaudio-utils installed?)")?;
    let input = c.stdin.take().context("no speaker input")?;
    Ok((c, input))
}

pub fn samples(bytes: &[u8]) -> Vec<i16> {
    let (pairs, _) = bytes.as_chunks::<2>();
    pairs.iter().map(|b| i16::from_le_bytes(*b)).collect()
}

pub fn raw(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

/// One round of ringing, silence included.
fn tone(incoming: bool) -> Vec<i16> {
    // (frequency, seconds); frequency 0 is a pause.
    let (notes, volume): (&[(f32, f32)], f32) = if incoming {
        let up = [(659.0, 0.16), (784.0, 0.16), (988.0, 0.32), (0.0, 0.22)];
        (
            &[up[0], up[1], up[2], up[3], up[0], up[1], up[2], (0.0, 1.6)],
            0.28,
        )
    } else {
        (&[(425.0, 1.0), (0.0, 3.0)], 0.08)
    };
    let mut out = Vec::new();
    for (freq, seconds) in notes {
        let n = (seconds * RATE as f32) as usize;
        // Fade the ends, or every note would start with a click.
        let fade = 160.0;
        out.extend((0..n).map(|i| {
            let edge = (i.min(n - i) as f32 / fade).min(1.0);
            let wave = (i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin();
            (wave * edge * volume * f32::from(i16::MAX)) as i16
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_keep_their_value() {
        let s = [0, 1, -1, i16::MAX, i16::MIN];
        assert_eq!(samples(&raw(&s)), s);
    }

    #[test]
    fn ringing_has_pauses_and_no_clipping() {
        for incoming in [true, false] {
            let t = tone(incoming);
            let peak = t.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!(peak > 1000 && peak < 12_000);
            assert!(t[t.len() - RATE..].iter().all(|s| *s == 0));
        }
    }

    /// Needs a sound server whose microphone hears its own speaker, so it is
    /// not meant for a real desktop session.
    #[tokio::test]
    #[ignore = "needs a private sound server"]
    async fn what_is_played_is_heard() {
        use whatsapp_rust::async_channel::bounded;
        let (mic, heard) = bounded(200);
        let (speaker, play) = bounded(200);
        let sound = talk(mic, play).unwrap();
        for part in tone(true).as_chunks::<FRAME>().0 {
            speaker.send(part.to_vec()).await.unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        drop(sound);
        let mut frames = 0;
        let mut peak = 0;
        while let Ok(f) = heard.try_recv() {
            assert_eq!(f.len(), FRAME);
            frames += 1;
            peak = peak.max(f.iter().map(|s| s.unsigned_abs()).max().unwrap());
        }
        assert!(frames > 30, "only {frames} frames");
        assert!(peak > 3000, "too quiet: {peak}");
    }
}
