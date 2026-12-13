//! A single explicit transcription, tied to one saved voice take and one UI sheet.
mod backend;
mod sound;
use crate::{
    app::{Msg, Record, Sheet},
    model::{Mode, Phase, Take},
};
pub(crate) use backend::supported;
use iced::{Task, futures::SinkExt};
pub(crate) use sound::Receipt;
use std::{fmt, sync::Arc};
use tokio::sync::oneshot;

#[derive(Clone)]
pub(crate) struct Transcript(Arc<str>);
impl fmt::Debug for Transcript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Transcript(<private>)")
    }
}
impl Transcript {
    fn new(text: String) -> Result<Self, Problem> {
        if text.len() > 32_768 {
            return Err(Problem::Failed);
        }
        let text: String = text
            .chars()
            .filter(|c| {
                (!c.is_control() || *c == '\n')
                    && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            .collect();
        let text = text.trim();
        if text.is_empty() {
            return Err(Problem::Quiet);
        }
        Ok(Self(text.into()))
    }
    pub(crate) fn plain(&self) -> &str {
        &self.0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Problem {
    Offline,
    Denied,
    TooLong,
    Changed,
    Busy,
    Cancelled,
    Decode,
    Quiet,
    Timeout,
    Failed,
}
impl Problem {
    pub fn label(self) -> &'static str {
        match self {
            Self::Offline => {
                "Local transcription is unavailable. Check your desktop’s AI settings."
            }
            Self::Denied => "Permission was not granted. Your recording is unchanged.",
            Self::TooLong => "This take exceeds the local speech model’s limit.",
            Self::Changed => "This take changed or moved. Record it again to transcribe it.",
            Self::Busy => "The local model is busy. Try again shortly.",
            Self::Cancelled => "Transcription cancelled.",
            Self::Decode => "This recording couldn’t be prepared. The saved file is unchanged.",
            Self::Quiet => "No speech was detected in this take.",
            Self::Timeout => "Local transcription timed out.",
            Self::Failed => "The local model couldn’t finish this take.",
        }
    }
    pub fn retry(self) -> bool {
        !matches!(self, Self::Changed | Self::TooLong | Self::Quiet)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Preparing,
    Queued,
    Consent,
    Loading,
    Running,
}
impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Preparing => "Preparing audio…",
            Self::Queued => "Waiting for local AI…",
            Self::Consent => "Waiting for permission…",
            Self::Loading => "Loading the speech model…",
            Self::Running => "Transcribing on this device…",
        }
    }
}
#[derive(Debug, Clone, Default)]
pub(crate) enum Page {
    #[default]
    Review,
    Working(Stage),
    Ready(Transcript),
    Error(Problem),
}
#[derive(Clone, Debug)]
pub(crate) enum Reply {
    Copied(bool),
    Probed(Option<backend::Limits>),
    Progress(Stage),
    Finished(Result<Transcript, Problem>),
}
#[derive(Default)]
pub(crate) struct Speech {
    pub(crate) generation: u64,
    pub copied: Option<bool>,
    limits: Option<backend::Limits>,
    cancel: Option<oneshot::Sender<()>>,
    pub page: Page,
    pub index: usize,
    pub from_recent: bool,
}
impl Speech {
    pub(crate) fn retire(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.cancel.take();
        self.page = Page::Review;
        self.copied = None;
    }
    pub(crate) fn clear(&mut self) {
        self.retire();
        self.limits = None
    }
    pub(crate) fn offers(&self, t: &Take) -> bool {
        self.limits.is_some_and(|l| {
            t.mode == Mode::Voice
                && t.voice.is_some()
                && t.duration <= l.seconds * 1000
                && t.duration * 32 <= l.bytes
        })
    }
    fn response(&mut self, id: u64, r: Reply) {
        if id != self.generation {
            return;
        }
        match r {
            Reply::Copied(ok) if matches!(self.page, Page::Ready(_)) => self.copied = Some(ok),
            Reply::Probed(l) if self.cancel.is_none() => self.limits = l,
            Reply::Progress(step) if self.cancel.is_some() => self.page = Page::Working(step),
            Reply::Finished(out) if self.cancel.take().is_some() => {
                self.page = match out {
                    Ok(t) => Page::Ready(t),
                    Err(e) => Page::Error(e),
                };
            }
            _ => {}
        }
    }
}

impl Record {
    pub(crate) fn probe_speech(&mut self) -> Task<Msg> {
        self.speech.clear();
        if cfg!(test)
            || self.mode != Mode::Voice
            || self.quitting
            || !self.recent.iter().any(|t| t.voice.is_some())
        {
            return Task::none();
        }
        if !supported() {
            return Task::none();
        };
        let id = self.speech.generation;
        Task::perform(backend::probe(), move |v| Msg::Speech(id, Reply::Probed(v)))
    }
    pub(crate) fn show_transcript(&mut self, index: usize) -> Task<Msg> {
        let recent = self.sheet == Sheet::Recent;
        if self.mode != Mode::Voice
            || self.phase().active()
            || self.phase().busy()
            || !(recent || self.sheet == Sheet::Main && self.phase() == Phase::Saved && index == 0)
            || !self
                .recent
                .get(index)
                .is_some_and(|t| self.speech.offers(t))
        {
            return Task::none();
        }
        self.speech.retire();
        self.speech.index = index;
        self.speech.from_recent = recent;
        self.sheet = Sheet::Transcript;
        crate::app::focus("transcribe-now")
    }
    pub(crate) fn back_from_transcript(&mut self) -> Task<Msg> {
        self.speech.retire();
        self.sheet = if self.speech.from_recent {
            Sheet::Recent
        } else {
            Sheet::Main
        };
        crate::app::focus(if self.speech.from_recent {
            "done"
        } else {
            "transcribe"
        })
    }
    pub(crate) fn receive_speech(&mut self, id: u64, reply: Reply) {
        self.speech.response(id, reply)
    }
    pub(crate) fn run_transcript(&mut self) -> Task<Msg> {
        if self.sheet != Sheet::Transcript
            || self.mode != Mode::Voice
            || !matches!(&self.speech.page, Page::Review | Page::Error(_))
            || matches!(&self.speech.page,Page::Error(p) if !p.retry())
        {
            return Task::none();
        }
        let Some(take) = self
            .recent
            .get(self.speech.index)
            .filter(|t| self.speech.offers(t))
            .cloned()
        else {
            return Task::none();
        };
        self.speech.retire();
        let id = self.speech.generation;
        let (tx, rx) = oneshot::channel::<()>();
        self.speech.cancel = Some(tx);
        self.speech.page = Page::Working(Stage::Preparing);
        let focus = crate::app::focus("done");
        let stream = iced::stream::channel::<Msg>(8, async move |mut output| {
            let mut events = output.clone();
            let request = backend::transcribe(take, move |stage| {
                let _ = events.try_send(Msg::Speech(id, Reply::Progress(stage)));
            });
            if let Some(result) = until_cancelled(rx, request).await {
                let _ = output.send(Msg::Speech(id, Reply::Finished(result))).await;
            }
        });
        Task::batch([focus, Task::run(stream, |m| m)])
    }
}
// If the view is already gone, do not poll the audio request, even once.
async fn until_cancelled<T>(
    rx: oneshot::Receiver<()>,
    request: impl Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        _ = rx => None,
        result = request => Some(result),
    }
}
#[cfg(test)]
mod tests;
