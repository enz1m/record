//! Private staging, no-overwrite publication, cancellation and recovery.
use crate::{
    model::*,
    pipeline::{self, Result, VideoSink},
};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::TempDir;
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
    plan: Plan,
    video: Option<VideoSink>,
    audio: Option<BufWriter<File>>,
    frames: u64,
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
            .prefix(".record-take-")
            .tempdir_in(folder)
            .map_err(|_| Problem::Storage)?;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))
            .map_err(|_| Problem::Storage)?;
        let video = if plan.mode == Mode::Video {
            Some(VideoSink::new(
                &dir.path().join("camera.mkv"),
                plan.prefs.video,
                plan.prefs.resolution,
            )?)
        } else {
            None
        };
        let audio = if plan.microphone() {
            Some(BufWriter::new(
                File::options()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(dir.path().join("audio.s16le"))
                    .map_err(|_| Problem::Storage)?,
            ))
        } else {
            None
        };
        Ok(Self {
            dir,
            plan,
            video,
            audio,
            frames: 0,
            samples: 0,
        })
    }
    pub fn frame(&mut self, pixels: &[u8]) -> Result<()> {
        let sink = self.video.as_mut().ok_or(Problem::Encoder)?;
        // When recording two devices, follow captured PCM if their clocks
        // diverge by more than two frames. Avoid long-take A/V drift.
        let needed = if self.plan.microphone() {
            sync_count(self.frames, self.samples)
        } else {
            1
        };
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
        if self.duration() == 0 && self.samples == 0 {
            return None;
        }
        let _ = self.flush();
        Some(self.dir.keep())
    }
    fn flush(&mut self) -> Result<()> {
        if let Some(mut a) = self.audio.take() {
            a.flush().map_err(|_| Problem::Storage)?;
            a.get_ref().sync_all().map_err(|_| Problem::Storage)?;
        }
        if let Some(s) = self.video.take() {
            s.finish()?
        }
        Ok(())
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
                .arg(self.dir.path().join("camera.mkv"));
        }
        if self.plan.microphone() {
            if self.samples == 0 {
                return Err(Problem::Empty);
            }
            c.args([
                "-protocol_whitelist",
                "file",
                "-f",
                "s16le",
                "-ar",
                "48000",
                "-ac",
                "1",
                "-i",
            ])
            .arg(self.dir.path().join("audio.s16le"));
        }
        if video {
            c.args(["-map", "0:v:0", "-c:v", "copy"]);
            if self.plan.microphone() {
                c.args([
                    "-map",
                    "1:a:0",
                    "-af",
                    "apad",
                    "-shortest",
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
    pub fn finish(&mut self, photo: Option<&[u8]>) -> Result<Take> {
        self.flush()?;
        let ext = self.plan.prefs.ext(self.plan.mode);
        let out = self.dir.path().join(format!("ready.{ext}"));
        if self.plan.mode == Mode::Photo {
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
        } else {
            self.encode(&out)?;
        }
        let token = self
            .dir
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix(".record-take-"))
            .ok_or(Problem::Storage)?;
        let name = format!(
            "{} {} {token}.{ext}",
            self.plan.mode.name(),
            jiff::Zoned::now().strftime("%Y-%m-%d %H-%M-%S")
        );
        let path = self.dir.path().parent().ok_or(Problem::Storage)?.join(name);
        let file = publish(&out, &path)?;
        let voice = if self.plan.mode == Mode::Voice && (cfg!(test) || crate::speech::supported()) {
            // Remove the staging name before recording identity; a second link is disallowed.
            fs::remove_file(&out).ok().and_then(|()| {
                crate::speech::Receipt::issue(&file, self.plan.prefs.audio, self.duration())
            })
        } else {
            None
        };
        Ok(Take {
            voice,
            path,
            mode: self.plan.mode,
            duration: self.duration(),
        })
    }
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
