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
    pub fn name(self) -> &'static str {
        match self {
            Self::Photo => "Photo",
            Self::Video => "Video",
            Self::Voice => "Voice",
        }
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
#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub enum Device {
    #[default]
    Pulse,
    Alsa,
}
#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Prefs {
    pub photo: Photo,
    pub resolution: Resolution,
    pub video: Video,
    pub audio: Audio,
    pub camera: u8,
    pub device: Device,
    pub blur: bool,
}
pub fn sandboxed() -> bool {
    static FLATPAK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLATPAK.get_or_init(|| std::path::Path::new("/.flatpak-info").exists())
}
impl Prefs {
    pub fn for_runtime(mut self, flatpak: bool) -> Self {
        // The Freedesktop runtime ships VP8 and PulseAudio without libx264 or ALSA.
        if flatpak {
            self.video = Video::Webm;
            self.device = Device::Pulse;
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
        (bytes.len() <= 4096 && prefs.camera < 4).then_some(prefs)
    }
    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        if self.camera >= 4 {
            return Err(std::io::Error::other("invalid camera"));
        }
        enzui_core::atomic_state::save_atomic_raw(path, &serde_json::to_vec(&self)?)
    }
    pub fn ext(self, m: Mode) -> &'static str {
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
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub mode: Mode,
    pub prefs: Prefs,
    pub video_mic: bool,
}
impl Plan {
    pub fn microphone(self) -> bool {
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
    Backend,
    Disconnected,
    Encoder,
    Storage,
    Empty,
    Timeout,
}
impl Problem {
    pub fn title(self) -> &'static str {
        match self {
            Self::Resolution => "Camera mode unavailable",
            Self::CameraAbsent => "Camera not found",
            Self::CameraDenied => "Camera access denied",
            Self::CameraBusy => "Camera in use",
            Self::MicAbsent => "Microphone unavailable",
            Self::MicDenied => "Microphone access denied",
            Self::Disconnected => "Capture interrupted",
            Self::Backend => "FFmpeg unavailable",
            Self::Encoder => "Encoding failed",
            Self::Storage => "Unable to save",
            Self::Empty => "Take too short",
            Self::Timeout => "Device stopped responding",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Self::Resolution => "Try 640 × 480 in Settings or switch cameras.",
            Self::CameraAbsent => "Connect a camera or choose another device in Settings.",
            Self::CameraBusy => "Close other camera apps and try again.",
            Self::CameraDenied | Self::MicDenied => {
                "Check the device permissions on your desktop, then retry."
            }
            Self::MicAbsent => "Check your default input or select another audio system.",
            Self::Backend => "Install FFmpeg with camera and audio support before recording.",
            Self::Disconnected | Self::Timeout => "Check your input, then start a new take.",
            Self::Encoder => "Try another format or check the installed FFmpeg codecs.",
            Self::Storage => "Check free space and access to your media folders.",
            Self::Empty => "Wait for the recording indicator before stopping.",
        }
    }
}
#[derive(Debug, Clone)]
pub struct Take {
    pub(crate) voice: Option<crate::speech::Receipt>,
    pub path: PathBuf,
    pub mode: Mode,
    pub duration: u64,
}
#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    pub phase: Phase,
    pub ms: u64,
    pub image: Option<Handle>,
    pub blurred: bool,
    pub wave: VecDeque<f32>,
    pub saved: Option<Take>,
    pub problem: Option<Problem>,
    pub recovery: Option<PathBuf>,
}
impl Snapshot {
    pub fn copy_from(&mut self, other: &Self) {
        self.phase = other.phase;
        self.ms = other.ms;
        self.image.clone_from(&other.image);
        self.blurred = other.blurred;
        self.wave.clone_from(&other.wave);
        self.saved.clone_from(&other.saved);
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
