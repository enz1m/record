//! The selection is an app-created receipt for a file published this session.
use super::Problem;
use crate::model::{Audio, Mode, Take};
use rustix::fs::OFlags;
use std::{
    fs::{File, Metadata},
    io::Read,
    os::fd::OwnedFd,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    process::Stdio,
    time::Duration,
};
use tokio::io::AsyncReadExt;

pub const SECONDS: u64 = 60;
const MAX_FILE: u64 = 8 * 1024 * 1024;
const RATE: u64 = 16_000;
pub const MAX_PCM: u64 = RATE * 2 * SECONDS;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    dev: u64,
    ino: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
impl Identity {
    fn of(m: &Metadata) -> Option<Self> {
        (m.is_file()
            && m.nlink() == 1
            && m.uid() == rustix::process::geteuid().as_raw()
            && m.mode() & 0o7777 == 0o600
            && (1..=MAX_FILE).contains(&m.len()))
        .then_some(Self {
            dev: m.dev(),
            ino: m.ino(),
            len: m.len(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Receipt {
    file: Identity,
    format: Audio,
    ms: u64,
}
impl Receipt {
    pub fn issue(published: &File, format: Audio, ms: u64) -> Option<Self> {
        if !(1..=SECONDS * 1000).contains(&ms) {
            return None;
        }
        Some(Self {
            file: Identity::of(&published.metadata().ok()?)?,
            format,
            ms,
        })
    }
    fn check(&self, f: &File) -> Result<(), Problem> {
        (f.metadata().ok().as_ref().and_then(Identity::of).as_ref() == Some(&self.file))
            .then_some(())
            .ok_or(Problem::Changed)
    }
    fn input(&self) -> (&'static str, &'static str) {
        match self.format {
            Audio::Wav => ("wav", "wav"),
            Audio::Flac => ("flac", "flac"),
            Audio::Opus => ("opus", "ogg"),
        }
    }
    fn verify(&self, bytes: &[u8]) -> bool {
        match self.format {
            Audio::Wav => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(&b"WAVE"[..]),
            Audio::Flac => bytes.starts_with(b"fLaC"),
            Audio::Opus => {
                bytes.starts_with(b"OggS")
                    && bytes[..bytes.len().min(96)]
                        .windows(8)
                        .any(|w| w == b"OpusHead")
            }
        }
    }
}

fn read(t: &Take) -> Result<(OwnedFd, &'static str), Problem> {
    let stamp = t.voice.as_ref().ok_or(Problem::Changed)?;
    let (ext, format) = stamp.input();
    if t.mode != Mode::Voice
        || t.duration != stamp.ms
        || !t.path.is_absolute()
        || t.path.extension().and_then(|s| s.to_str()) != Some(ext)
    {
        return Err(Problem::Changed);
    }
    let file = File::options()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(&t.path)
        .map_err(|_| Problem::Changed)?;
    stamp.check(&file)?;
    let mut bytes = Vec::with_capacity(stamp.file.len as usize);
    Read::take(&file, stamp.file.len + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Problem::Changed)?;
    stamp.check(&file)?;
    if bytes.len() as u64 != stamp.file.len || !stamp.verify(&bytes) {
        return Err(Problem::Changed);
    }
    let fd = enzui_ai::sealed_memfd("record-input", &bytes).map_err(|_| Problem::Decode)?;
    Ok((fd, format))
}

pub(crate) async fn pcm(t: Take) -> Result<Vec<u8>, Problem> {
    let ms = t.duration;
    let (fd, format) = tokio::task::spawn_blocking(move || read(&t))
        .await
        .map_err(|_| Problem::Decode)??;
    let decode = async {
        let mut cmd = tokio::process::Command::from(crate::pipeline::ffmpeg());
        let mut child = cmd
            .kill_on_drop(true)
            .args([
                "-xerror",
                "-protocol_whitelist",
                "pipe",
                "-f",
                format,
                "-i",
                "pipe:0",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-t",
                "60.05",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-c:a",
                "pcm_s16le",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .stdin(Stdio::from(fd))
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| Problem::Decode)?;
        let mut bytes = Vec::with_capacity((ms * 32).min(MAX_PCM) as usize);
        let stdout = child.stdout.take().ok_or(Problem::Decode)?;
        stdout
            .take(MAX_PCM + 2)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| Problem::Decode)?;
        let n = bytes.len() as u64;
        if n > MAX_PCM {
            return Err(Problem::TooLong);
        }
        if !child.wait().await.map_err(|_| Problem::Decode)?.success()
            || n == 0
            || !n.is_multiple_of(2)
            || n.abs_diff(ms * 32) > 3200
        {
            return Err(Problem::Decode);
        }
        Ok(bytes)
    };
    tokio::time::timeout(Duration::from_secs(8), decode)
        .await
        .map_err(|_| Problem::Timeout)?
}
