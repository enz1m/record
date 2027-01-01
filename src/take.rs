//! Private staging, no-overwrite publication, cancellation and recovery.
//!
//! What is staged can be played at any time: a recording that could not be
//! finished is published as it is, at once or when Record next starts.
use crate::{
    model::*,
    pipeline::{self, Result, VideoSink},
};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    os::unix::fs::{DirBuilderExt, FileExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Instant,
};
use tempfile::TempDir;
const PREFIX: &str = ".record-take-";
const CAMERA: &str = "camera.mkv";
const SOUND: &str = "audio.wav";
/// Sound without a header, as earlier versions staged it.
const RAW_SOUND: &str = "audio.s16le";
const HEADER: u64 = 44;
/// A recording ends while this much is left, so that it can still be saved.
const MIN_FREE: u64 = 256 << 20;

fn free_bytes(folder: &Path) -> Option<u64> {
    let stat = rustix::fs::statvfs(folder).ok()?;
    Some(stat.f_bavail.saturating_mul(stat.f_frsize))
}
pub fn disk_low(folder: &Path) -> bool {
    free_bytes(folder).is_some_and(|free| free < MIN_FREE)
}
/// The header of a mono WAV file. Players read a file with the largest size to its end.
fn wav_header(bytes: u64) -> [u8; HEADER as usize] {
    let data = u32::try_from(bytes).unwrap_or(u32::MAX);
    let rate = SAMPLE_RATE as u32;
    let mut header = [0; HEADER as usize];
    header[..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&data.saturating_add(36).to_le_bytes());
    header[8..16].copy_from_slice(b"WAVEfmt ");
    header[16..20].copy_from_slice(&16_u32.to_le_bytes());
    header[20..22].copy_from_slice(&1_u16.to_le_bytes());
    header[22..24].copy_from_slice(&1_u16.to_le_bytes());
    header[24..28].copy_from_slice(&rate.to_le_bytes());
    header[28..32].copy_from_slice(&(rate * 2).to_le_bytes());
    header[32..34].copy_from_slice(&2_u16.to_le_bytes());
    header[34..36].copy_from_slice(&16_u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..].copy_from_slice(&data.to_le_bytes());
    header
}
/// Writes the size of the sound into its header and returns that size.
fn seal(sound: &File) -> std::io::Result<u64> {
    let bytes = sound.metadata()?.len().saturating_sub(HEADER);
    sound.write_all_at(&wav_header(bytes), 0)?;
    Ok(bytes)
}
fn name(mode: Mode, at: &jiff::Zoned, token: &str, ext: &str) -> String {
    format!(
        "{} {} {token}.{ext}",
        mode.name(),
        at.strftime("%Y-%m-%d %H-%M-%S")
    )
}
fn token(staging: &Path) -> Option<&str> {
    staging.file_name()?.to_str()?.strip_prefix(PREFIX)
}
pub fn directory(mode: Mode) -> Result<PathBuf> {
    let root = match mode {
        Mode::Voice => dirs::audio_dir(),
        Mode::Photo => dirs::picture_dir(),
        Mode::Video => dirs::video_dir(),
    };
    let folder = root
        .or_else(|| {
            dirs::home_dir().map(|d| {
                d.join(match mode {
                    Mode::Voice => "Music",
                    Mode::Photo => "Pictures",
                    Mode::Video => "Videos",
                })
            })
        })
        .filter(|p| p.is_absolute())
        .ok_or(Problem::Storage)?;
    Ok(folder.join("Record"))
}
pub fn sync_count(frames: u64, samples: u64) -> u8 {
    let target = samples.saturating_mul(FPS) / SAMPLE_RATE;
    if frames > target + 2 {
        0
    } else if target > frames + 2 {
        2
    } else {
        1
    }
}
pub struct Draft {
    dir: TempDir,
    /// Tells a recording in progress from one that was left behind.
    _lock: File,
    plan: Plan,
    video: Option<VideoSink>,
    audio: Option<BufWriter<File>>,
    frames: u64,
    silent_start: Option<(Instant, u64)>,
    last: Option<bytes::Bytes>,
    samples: u64,
}
impl Draft {
    pub fn new(folder: &Path, plan: Plan) -> Result<Self> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
            .map_err(|_| Problem::Storage)?;
        if !fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
            return Err(Problem::Storage);
        }
        let dir = tempfile::Builder::new()
            .prefix(PREFIX)
            .tempdir_in(folder)
            .map_err(|_| Problem::Storage)?;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))
            .map_err(|_| Problem::Storage)?;
        let lock = File::open(dir.path()).map_err(|_| Problem::Storage)?;
        lock.try_lock().map_err(|_| Problem::Storage)?;
        let video = if plan.mode == Mode::Video {
            Some(VideoSink::new(
                &dir.path().join(CAMERA),
                plan.prefs.video,
                plan.prefs.resolution,
            )?)
        } else {
            None
        };
        let audio = if plan.microphone() {
            let mut sound = BufWriter::new(
                File::options()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(dir.path().join(SOUND))
                    .map_err(|_| Problem::Storage)?,
            );
            sound
                .write_all(&wav_header(u64::MAX))
                .map_err(|_| Problem::Storage)?;
            Some(sound)
        } else {
            None
        };
        Ok(Self {
            dir,
            _lock: lock,
            plan,
            video,
            audio,
            frames: 0,
            silent_start: None,
            last: None,
            samples: 0,
        })
    }
    pub fn resume(&mut self) {
        self.silent_start = None;
    }
    pub fn frame(&mut self, pixels: &bytes::Bytes) -> Result<()> {
        let sink = self.video.as_mut().ok_or(Problem::Encoder)?;
        // When recording two devices, follow captured PCM if their clocks
        // diverge by more than two frames. Avoid long-take A/V drift.
        let needed = if self.plan.microphone() {
            u64::from(sync_count(self.frames, self.samples))
        } else {
            let (start, first) = *self
                .silent_start
                .get_or_insert_with(|| (Instant::now(), self.frames));
            let elapsed = (start.elapsed().as_nanos() * u128::from(FPS) / 1_000_000_000) as u64;
            (first + elapsed + 1).saturating_sub(self.frames)
        };
        if needed > 0 && self.plan.microphone() {
            self.last = Some(pixels.clone());
        }
        for _ in 0..needed {
            sink.frame(pixels)?;
            self.frames += 1
        }
        Ok(())
    }
    pub fn audio(&mut self, pcm: &[u8]) -> Result<()> {
        self.audio
            .as_mut()
            .ok_or(Problem::Encoder)?
            .write_all(pcm)
            .map_err(|_| Problem::Storage)?;
        self.samples += pcm.len() as u64 / 2;
        Ok(())
    }
    /// Removes the sound after the first `samples`.
    pub fn cut(&mut self, samples: u64) -> Result<()> {
        if let Some(sound) = self.audio.as_mut()
            && samples < self.samples
        {
            sound
                .flush()
                .and_then(|()| sound.get_ref().set_len(HEADER + samples * 2))
                .map_err(|_| Problem::Storage)?;
            self.samples = samples;
        }
        Ok(())
    }
    pub fn is_empty(&self) -> bool {
        self.frames == 0 && self.samples == 0
    }
    pub fn samples(&self) -> u64 {
        self.samples
    }
    pub fn duration(&self) -> u64 {
        if self.plan.mode == Mode::Video {
            self.frames * 1000 / FPS
        } else {
            self.samples * 1000 / SAMPLE_RATE
        }
    }
    pub fn recover(mut self) -> Option<PathBuf> {
        if self.is_empty() {
            return None;
        }
        let _ = self.flush();
        Some(self.dir.keep())
    }
    fn flush(&mut self) -> Result<()> {
        // Both files are closed properly even if one of them fails.
        let sound = self.audio.take().map_or(Ok(()), |mut a| {
            let flushed = a.flush();
            let sealed = seal(a.get_ref());
            flushed
                .and(sealed)
                .and_then(|_| a.get_ref().sync_all())
                .map_err(|_| Problem::Storage)
        });
        let picture = self.video.take().map_or(Ok(()), |mut video| {
            if let Some(last) = self.last.take() {
                let target = self.samples.saturating_mul(FPS).div_ceil(SAMPLE_RATE);
                while self.frames < target {
                    video.frame(&last)?;
                    self.frames += 1;
                }
            }
            video.finish()
        });
        sound.and(picture)
    }
    fn encode(&self, out: &Path) -> Result<()> {
        let mut c = pipeline::ffmpeg();
        c.arg("-n");
        let video = self.plan.mode == Mode::Video;
        if video {
            if self.frames == 0 {
                return Err(Problem::Empty);
            }
            c.args(["-protocol_whitelist", "file", "-f", "matroska", "-i"])
                .arg(self.dir.path().join(CAMERA));
        }
        if self.plan.microphone() {
            if self.samples == 0 {
                return Err(Problem::Empty);
            }
            c.args(["-protocol_whitelist", "file", "-f", "wav", "-i"])
                .arg(self.dir.path().join(SOUND));
        }
        if video {
            c.args(["-map", "0:v:0", "-c:v", "copy"]);
            if self.plan.microphone() {
                c.args([
                    "-map",
                    "1:a:0",
                    "-c:a",
                    if self.plan.prefs.video == Video::Mp4 {
                        "aac"
                    } else {
                        "libopus"
                    },
                ]);
            } else {
                c.arg("-an");
            }
            if self.plan.prefs.video == Video::Mp4 {
                c.args(["-movflags", "+faststart"]);
            }
        } else {
            c.args([
                "-map",
                "0:a:0",
                "-c:a",
                match self.plan.prefs.audio {
                    Audio::Wav => "pcm_s16le",
                    Audio::Flac => "flac",
                    Audio::Opus => "libopus",
                },
            ]);
        }
        c.args(["-threads", "2", "-map_metadata", "-1"]).arg(out);
        pipeline::run(&mut c)
    }
    /// Whether the finished file fits beside what is staged.
    fn fits(&self) -> Result<()> {
        let staged: u64 = [CAMERA, SOUND]
            .iter()
            .filter_map(|file| self.dir.path().join(file).metadata().ok())
            .map(|m| m.len())
            .sum();
        match free_bytes(self.dir.path()) {
            Some(free) if free < staged + staged / 8 => Err(Problem::Storage),
            _ => Ok(()),
        }
    }
    pub fn finish(&mut self, photo: Option<&[u8]>) -> Result<Take> {
        let flushed = self.flush();
        let mode = self.plan.mode;
        let ext = self.plan.prefs.ext(mode);
        let out = self.dir.path().join(format!("ready.{ext}"));
        let token = token(self.dir.path()).ok_or(Problem::Storage)?;
        let folder = self.dir.path().parent().ok_or(Problem::Storage)?;
        let now = jiff::Zoned::now();
        let path = folder.join(name(mode, &now, token, ext));
        if mode == Mode::Photo {
            let px = photo
                .filter(|p| p.len() == self.plan.prefs.resolution.bytes())
                .ok_or(Problem::Empty)?;
            let (w, h) = self.plan.prefs.resolution.dims();
            let buffer = image::RgbaImage::from_raw(w, h, px.to_vec()).ok_or(Problem::Encoder)?;
            let rgb = image::DynamicImage::ImageRgba8(buffer).into_rgb8();
            if self.plan.prefs.photo == Photo::Jpeg {
                let mut f = BufWriter::new(File::create_new(&out).map_err(|_| Problem::Storage)?);
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 94)
                    .encode_image(&rgb)
                    .map_err(|_| Problem::Encoder)?;
                f.flush().map_err(|_| Problem::Storage)?;
            } else {
                rgb.save(&out).map_err(|_| Problem::Encoder)?
            }
        } else if self.is_empty() {
            return Err(Problem::Empty);
        } else if let Err(problem) = flushed
            .and_then(|()| self.fits())
            .and_then(|()| self.encode(&out))
        {
            // The take is kept in the form it was staged in.
            let _ = fs::remove_file(&out);
            let mut take =
                as_staged(self.dir.path(), mode, &now, self.duration()).ok_or(problem)?;
            take.problem = Some(problem);
            return Ok(take);
        }
        let file = publish(&out, &path)?;
        Ok(Take {
            voice: receipt(&file, &out, mode, self.plan.prefs.audio, self.duration()),
            path,
            mode,
            duration: self.duration(),
            problem: None,
        })
    }
}
fn receipt(
    file: &File,
    staged: &Path,
    mode: Mode,
    format: Audio,
    duration: u64,
) -> Option<crate::speech::Receipt> {
    if mode != Mode::Voice || !(cfg!(test) || crate::speech::supported()) {
        return None;
    }
    // Remove the staging name before recording identity; a second link is disallowed.
    fs::remove_file(staged).ok()?;
    crate::speech::Receipt::issue(file, format, duration)
}
/// Publishes the staged picture and sound without another copy.
fn as_staged(staging: &Path, mode: Mode, at: &jiff::Zoned, duration: u64) -> Option<Take> {
    let (folder, token) = (staging.parent()?, token(staging)?);
    let mut first = None;
    for (staged, ext, least) in [(CAMERA, "mkv", 1), (SOUND, "wav", HEADER + 1)] {
        let staged = staging.join(staged);
        if !staged.metadata().is_ok_and(|m| m.len() >= least) {
            continue;
        }
        let path = folder.join(name(mode, at, token, ext));
        let file = publish(&staged, &path).ok()?;
        first.get_or_insert(Take {
            voice: receipt(&file, &staged, mode, Audio::Wav, duration),
            path,
            mode,
            duration,
            problem: None,
        });
    }
    first
}
/// Saves the recordings that were in progress when Record was closed by force or
/// the session ended, oldest first.
pub fn save_left_behind() -> Vec<Take> {
    [Mode::Voice, Mode::Video]
        .into_iter()
        .filter_map(|mode| Some((mode, fs::read_dir(directory(mode).ok()?).ok()?)))
        .flat_map(|(mode, folder)| folder.flatten().map(move |entry| (mode, entry)))
        .filter(|(_, entry)| {
            token(&entry.path()).is_some() && entry.file_type().is_ok_and(|t| t.is_dir())
        })
        .filter_map(|(mode, entry)| save_staged(&entry.path(), mode))
        .collect()
}
pub fn save_staged(staging: &Path, mode: Mode) -> Option<Take> {
    let lock = File::open(staging).ok()?;
    lock.try_lock().ok()?;
    let (camera, sound) = (staging.join(CAMERA), staging.join(SOUND));
    let raw = staging.join(RAW_SOUND);
    let time = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
    let at = [&camera, &sound, &raw]
        .into_iter()
        .filter_map(|path| time(path))
        .max()
        .and_then(|t| jiff::Timestamp::try_from(t).ok())
        .map_or_else(jiff::Zoned::now, |t| {
            t.to_zoned(jiff::tz::TimeZone::system())
        });
    if raw.metadata().is_ok_and(|m| m.len() > 0) && !sound.exists() {
        let mut c = pipeline::ffmpeg();
        c.args(["-n", "-protocol_whitelist", "file", "-f", "s16le"])
            .args(["-ar", "48000", "-ac", "1", "-i"])
            .arg(&raw)
            .args(["-c:a", "copy"])
            .arg(&sound);
        if pipeline::run(&mut c).is_err() {
            let _ = fs::remove_file(&sound);
            return None;
        }
    }
    let samples = match sound.metadata() {
        Ok(file) => {
            // Without this the header still says to read the sound to its end.
            let _ = File::options()
                .write(true)
                .open(&sound)
                .and_then(|sound| seal(&sound));
            file.len().saturating_sub(HEADER) / 2
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(_) => return None,
    };
    let whole = staging.join("ready.mkv");
    let _ = fs::remove_file(&whole);
    if mode == Mode::Video && camera.metadata().is_ok_and(|m| m.len() > 0) {
        // Also writes the length and index that an interrupted file lacks.
        let mut c = pipeline::ffmpeg();
        c.args(["-n", "-protocol_whitelist", "file", "-i"])
            .arg(&camera);
        if samples > 0 {
            c.args(["-protocol_whitelist", "file", "-i"]).arg(&sound);
            c.args(["-map", "0:v:0", "-map", "1:a:0", "-c:a", "libopus"]);
        }
        c.args(["-c:v", "copy"]).arg(&whole);
        if pipeline::run(&mut c).is_ok() && fs::rename(&whole, &camera).is_ok() {
            let _ = fs::remove_file(&sound);
        } else {
            let _ = fs::remove_file(&whole);
        }
    }
    let duration = if samples > 0 {
        samples * 1000 / SAMPLE_RATE
    } else {
        pipeline::length(&camera).unwrap_or(0)
    };
    let take = as_staged(staging, mode, &at, duration);
    if take.is_some() || samples == 0 {
        for file in [&camera, &sound, &raw] {
            let empty = file.metadata().is_ok_and(|m| m.len() <= HEADER);
            if take.is_some() || empty {
                let _ = fs::remove_file(file);
            }
        }
        // Stays if anything else is in it.
        let _ = fs::remove_dir(staging);
    }
    take
}
pub fn publish(out: &Path, dest: &Path) -> Result<File> {
    if !fs::symlink_metadata(out).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Err(Problem::Storage);
    }
    let f = File::open(out).map_err(|_| Problem::Storage)?;
    f.set_permissions(fs::Permissions::from_mode(0o600))
        .and_then(|_| f.sync_all())
        .map_err(|_| Problem::Storage)?;
    // The link publishes the completed inode atomically and cannot replace any
    // existing name. Both paths are in the same filesystem.
    fs::hard_link(out, dest).map_err(|_| Problem::Storage)?;
    Ok(f)
}
