//! Capture policy and safe, local preferences. No file path from these
//! preferences is ever interpreted as an input, command, or output path.
use iced::widget::image::Handle;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::PathBuf};

pub const W: u32 = 640;
pub const H: u32 = 480;
pub const FPS: u64 = 24;
#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub enum Resolution {
    #[default]
    Standard,
    Hd,
}
impl Resolution {
    pub fn dims(self) -> (u32, u32) {
        match self {
            Self::Standard => (W, H),
            Self::Hd => (1280, 720),
        }
    }
    pub fn bytes(self) -> usize {
        let (w, h) = self.dims();
        (w * h * 4) as usize
    }
    pub fn args(self) -> &'static str {
        match self {
            Self::Standard => "640x480",
            Self::Hd => "1280x720",
        }
    }
}
pub const SAMPLE_RATE: u64 = 48_000;
pub const AUDIO_BYTES: usize = 4800; // 50 ms, mono signed 16-bit
pub const BARS: usize = 88;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Photo,
    Video,
    Voice,
}
impl Mode {
    pub fn camera(self) -> bool {
        self != Self::Voice
    }
    pub fn name(self) -> String {
        crate::i18n::tr(match self {
            Self::Photo => "record-photo",
            Self::Video => "record-video",
            Self::Voice => "record-voice",
        })
    }
    pub fn from_tab(i: usize) -> Option<Self> {
        [Self::Photo, Self::Video, Self::Voice].get(i).copied()
    }
    pub fn index(self) -> usize {
        match self {
            Self::Photo => 0,
            Self::Video => 1,
            Self::Voice => 2,
        }
    }
}
#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub enum Photo {
    #[default]
    Jpeg,
    Png,
}
#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub enum Video {
    #[default]
    Mp4,
    Webm,
}
#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub enum Audio {
    #[default]
    Wav,
    Flac,
    Opus,
}
/// A camera or microphone, by the id the media server knows it by.
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub name: String,
}
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Prefs {
    pub photo: Photo,
    pub resolution: Resolution,
    pub video: Video,
    pub audio: Audio,
    /// `None` uses the first camera.
    pub camera: Option<Source>,
    /// `None` follows the system default.
    pub microphone: Option<Source>,
    pub blur: bool,
}
pub fn sandboxed() -> bool {
    static FLATPAK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLATPAK.get_or_init(|| std::path::Path::new("/.flatpak-info").exists())
}
impl Prefs {
    pub fn for_runtime(mut self, flatpak: bool) -> Self {
        // The Freedesktop runtime ships VP8 without libx264.
        if flatpak {
            self.video = Video::Webm;
        }
        self
    }

    pub fn read(path: &std::path::Path) -> Option<Self> {
        use std::io::Read;
        let mut bytes = Vec::new();
        enzui_core::atomic_state::open_state_file_nofollow(path)
            .ok()?
            .take(4097)
            .read_to_end(&mut bytes)
            .ok()?;
        let prefs: Self = serde_json::from_slice(&bytes).ok()?;
        (bytes.len() <= 4096).then_some(prefs)
    }
    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        enzui_core::atomic_state::save_atomic_raw(path, &serde_json::to_vec(self)?)
    }
    pub fn ext(&self, m: Mode) -> &'static str {
        match m {
            Mode::Photo => match self.photo {
                Photo::Jpeg => "jpg",
                Photo::Png => "png",
            },
            Mode::Video => match self.video {
                Video::Mp4 => "mp4",
                Video::Webm => "webm",
            },
            Mode::Voice => match self.audio {
                Audio::Wav => "wav",
                Audio::Flac => "flac",
                Audio::Opus => "opus",
            },
        }
    }
}
#[derive(Clone, Debug)]
pub struct Plan {
    pub mode: Mode,
    pub prefs: Prefs,
    pub video_mic: bool,
}
impl Plan {
    pub fn microphone(&self) -> bool {
        self.mode == Mode::Voice || self.mode == Mode::Video && self.video_mic
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Phase {
    #[default]
    Off,
    Opening,
    Preview,
    Recording,
    Paused,
    Saving,
    Saved,
    Error,
}
impl Phase {
    pub fn active(self) -> bool {
        matches!(self, Self::Recording | Self::Paused)
    }
    pub fn busy(self) -> bool {
        matches!(self, Self::Opening | Self::Saving)
    }
    pub fn terminal(self) -> bool {
        matches!(self, Self::Off | Self::Saved | Self::Error)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    CameraAbsent,
    Resolution,
    CameraDenied,
    CameraBusy,
    MicDenied,
    MicAbsent,
    /// Nothing is connected that could record.
    MicMissing,
    /// The chosen microphone is not connected, but another is.
    MicGone,
    Backend,
    Disconnected,
    Encoder,
    Storage,
    Empty,
    Timeout,
}
impl Problem {
    pub fn title(self) -> String {
        crate::i18n::tr(match self {
            Self::Resolution => "problem-resolution-title",
            Self::CameraAbsent => "problem-camera-absent-title",
            Self::CameraDenied => "problem-camera-denied-title",
            Self::CameraBusy => "problem-camera-busy-title",
            Self::MicAbsent => "problem-mic-absent-title",
            Self::MicMissing => "problem-mic-missing-title",
            Self::MicGone => "problem-mic-gone-title",
            Self::MicDenied => "problem-mic-denied-title",
            Self::Disconnected => "problem-disconnected-title",
            Self::Backend => "problem-backend-title",
            Self::Encoder => "problem-encoder-title",
            Self::Storage => "problem-storage-title",
            Self::Empty => "problem-empty-title",
            Self::Timeout => "problem-timeout-title",
        })
    }
    pub fn hint(self) -> String {
        crate::i18n::tr(match self {
            Self::Resolution => "problem-resolution-hint",
            Self::CameraAbsent => "problem-camera-absent-hint",
            Self::CameraBusy => "problem-camera-busy-hint",
            Self::CameraDenied | Self::MicDenied => "problem-denied-hint",
            Self::MicAbsent => "problem-mic-absent-hint",
            Self::MicMissing => "problem-mic-missing-hint",
            Self::MicGone => "problem-mic-gone-hint",
            Self::Backend => "problem-backend-hint",
            Self::Disconnected | Self::Timeout => "problem-input-hint",
            Self::Encoder => "problem-encoder-hint",
            Self::Storage => "problem-storage-hint",
            Self::Empty => "problem-empty-hint",
        })
    }
}
#[derive(Debug, Clone)]
pub struct Take {
    pub(crate) voice: Option<crate::speech::Receipt>,
    pub path: PathBuf,
    pub mode: Mode,
    pub duration: u64,
    /// Why the take was kept as it was recorded instead of in the chosen format.
    pub problem: Option<Problem>,
}
#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    pub phase: Phase,
    pub ms: u64,
    pub image: Option<Handle>,
    /// The cameras the desktop let Record see; empty until it has.
    pub cameras: Vec<Source>,
    pub blurred: bool,
    pub wave: VecDeque<f32>,
    /// Set once the microphone has delivered only digital silence for a while.
    pub no_sound: bool,
    pub mic_lost: bool,
    pub saved: Option<Take>,
    /// What ended the recording before the person did.
    pub stopped: Option<Problem>,
    pub problem: Option<Problem>,
    pub recovery: Option<PathBuf>,
}
impl Snapshot {
    pub fn copy_from(&mut self, other: &Self) {
        self.phase = other.phase;
        self.ms = other.ms;
        self.image.clone_from(&other.image);
        self.cameras.clone_from(&other.cameras);
        self.blurred = other.blurred;
        self.wave.clone_from(&other.wave);
        self.no_sound = other.no_sound;
        self.mic_lost = other.mic_lost;
        self.saved.clone_from(&other.saved);
        self.stopped = other.stopped;
        self.problem = other.problem;
        self.recovery.clone_from(&other.recovery);
    }

    pub fn signal(&mut self, pcm: &[u8]) {
        let peak = pcm
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
            .max()
            .unwrap_or(0);
        if self.wave.len() >= BARS {
            self.wave.pop_front();
        }
        self.wave.push_back((peak as f32 / 32768.).sqrt());
    }
}
pub fn display_time(ms: u64) -> String {
    let t = ms / 1000;
    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}
