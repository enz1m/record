//! One worker owns the input processes, latest preview and unpublished media.
use crate::{
    events::Events,
    focus,
    model::*,
    pipeline::{self, Input, Reader, Result, Route},
    take::{self, Draft},
};
use enzui_core::localization;
use iced::widget::image::Handle;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    /// Takes the photo or starts the video with the formats chosen by now.
    Shutter {
        microphone: bool,
        prefs: Box<Prefs>,
    },
    Pause,
    Resume,
    Save,
    Blur(bool),
}
const COMMAND_CAPACITY: usize = 8;
const DISK_CHECK: Duration = Duration::from_secs(2);
/// Two seconds of samples. A working microphone picks up some noise long before.
const NO_SOUND_AFTER: u64 = 2 * SAMPLE_RATE;
pub struct Session {
    control: SyncSender<Control>,
    abort: Arc<AtomicBool>,
    discard: Arc<AtomicBool>,
    visible: Arc<AtomicBool>,
    events: Events,
    live: Arc<Mutex<Snapshot>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Session {
    pub fn start(plan: Plan, source: Input, dir: PathBuf) -> Result<Self> {
        let events = Events::new();
        let visible = Arc::new(AtomicBool::new(true));
        let abort = Arc::<AtomicBool>::default();
        let discard = Arc::<AtomicBool>::default();
        let live = Arc::new(Mutex::new(Snapshot {
            phase: Phase::Opening,
            ..Snapshot::default()
        }));
        let (control, rx) = mpsc::sync_channel(COMMAND_CAPACITY);
        let mut worker = Worker {
            plan,
            source,
            dir,
            abort: abort.clone(),
            discard: discard.clone(),
            checked: Instant::now(),
            events: events.clone(),
            visible: visible.clone(),
            filter: None,
            preview: Cadence::default(),
            heard: false,
            sure: None,
            live: live.clone(),
            rx,
            snapshot: Snapshot {
                phase: Phase::Opening,
                ..Snapshot::default()
            },
            cam: None,
            mic: None,
            draft: None,
        };
        // The file name uses the language of the window.
        let localizer = localization::current();
        let thread = thread::Builder::new()
            .name("record-capture".into())
            .spawn(move || {
                localizer.scope(|| {
                    let result =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker.run()))
                            .unwrap_or(Err(Problem::Disconnected));
                    worker.cam.take();
                    worker.mic.take();
                    // An input that fails ends the recording; what it holds is kept.
                    let result = match result {
                        Err(err)
                            if worker.snapshot.phase != Phase::Saving
                                && worker.draft.as_ref().is_some_and(|d| !d.is_empty()) =>
                        {
                            worker.snapshot.stopped = Some(err);
                            worker.finish()
                        }
                        result => result,
                    };
                    if let Err(err) = result {
                        worker.snapshot.recovery = worker.draft.take().and_then(Draft::recover);
                        worker.snapshot.problem = Some(err);
                        worker.snapshot.phase = Phase::Error;
                        worker.snapshot.image = None;
                    }
                    worker.draft.take();
                    worker.publish()
                })
            })
            .map_err(|_| Problem::Backend)?;
        Ok(Self {
            control,
            abort,
            discard,
            events,
            visible,
            live,
            thread: Some(thread),
        })
    }
    fn wake(&self) {
        if let Some(t) = &self.thread {
            t.thread().unpark()
        }
    }
    pub fn send(&self, cmd: Control) -> bool {
        let ok = self.control.try_send(cmd).is_ok();
        if ok {
            self.wake()
        }
        ok
    }
    pub fn visible(&self, value: bool) {
        self.visible.store(value, Ordering::Release)
    }
    pub fn events(&self) -> &Events {
        &self.events
    }
    pub fn read(&self, s: &mut Snapshot) {
        let latest = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.copy_from(&latest);
        self.events.consumed();
        if self.thread.as_ref().is_some_and(|t| t.is_finished()) && !s.phase.terminal() {
            s.phase = Phase::Error;
            s.problem = Some(Problem::Disconnected)
        }
    }
    #[cfg(test)]
    pub fn snapshot(&self) -> Snapshot {
        let mut value = Snapshot::default();
        self.read(&mut value);
        value
    }
    /// Ends the session and removes what it recorded.
    pub fn cancel(&self) {
        self.discard.store(true, Ordering::Release);
        self.end()
    }
    fn end(&self) {
        self.abort.store(true, Ordering::Release);
        self.wake()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.end();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
// Bound preview bursts without dropping frames from the encoder.
#[derive(Default)]
struct Cadence {
    due: Option<Instant>,
}
impl Cadence {
    fn take(&mut self, now: Instant, paused: bool, force: bool) -> bool {
        let period = Duration::from_nanos(if paused { 2_000_000_000 } else { 1_000_000_000 } / FPS);
        let jitter = period / 3;
        let due = self.due.unwrap_or(now);
        if !force && now + jitter < due {
            return false;
        }
        self.due = Some(if force { now } else { due.max(now - jitter) } + period);
        true
    }
}
struct Worker {
    plan: Plan,
    source: Input,
    dir: PathBuf,
    rx: Receiver<Control>,
    abort: Arc<AtomicBool>,
    discard: Arc<AtomicBool>,
    checked: Instant,
    visible: Arc<AtomicBool>,
    events: Events,
    live: Arc<Mutex<Snapshot>>,
    snapshot: Snapshot,
    cam: Option<Reader>,
    mic: Option<Reader>,
    draft: Option<Draft>,
    filter: Option<focus::Filter>,
    preview: Cadence,
    /// Whether this take's microphone delivered anything but digital silence.
    heard: bool,
    /// The samples that surely come from the microphone while its stream may have moved.
    sure: Option<u64>,
}
impl Worker {
    fn publish(&self) {
        let mut latest = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        latest.copy_from(&self.snapshot);
        self.events.publish();
    }
    fn begin(&mut self) -> Result<()> {
        let draft = Draft::new(&self.dir, self.plan.clone())?;
        if take::disk_low(&self.dir) {
            return Err(Problem::Storage);
        }
        if self.plan.microphone() {
            self.mic = Some(Reader::start(&self.source, &self.plan, true)?);
            self.heard = false;
            // Asked while the input opens, so recording starts no later.
            if matches!(self.source, Input::Device)
                && let Some(connected) = pipeline::microphones()
            {
                pipeline::require_microphone(self.plan.prefs.microphone.as_ref(), &connected)?;
            }
        }
        self.draft = Some(draft);
        self.snapshot.phase = Phase::Opening;
        self.publish();
        Ok(())
    }
    fn lost_microphone(&mut self) -> Result<()> {
        let draft = self.draft.as_mut().ok_or(Problem::Empty)?;
        if let Some(samples) = self.sure.take() {
            draft.cut(samples)?;
        }
        self.snapshot.ms = draft.duration();
        self.mic.take();
        self.snapshot.phase = Phase::Paused;
        self.snapshot.mic_lost = true;
        self.publish();
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        // Release the devices before encoding or opening any output.
        self.cam.take();
        self.mic.take();
        self.filter.take();
        self.snapshot.phase = Phase::Saving;
        self.publish();
        let draft = self.draft.as_mut().ok_or(Problem::Empty)?;
        let last = match self.snapshot.image.as_ref() {
            Some(Handle::Rgba { pixels, .. }) => Some(pixels.as_ref()),
            _ => None,
        };
        let result = draft.finish(last)?;
        self.snapshot.ms = result.duration;
        self.snapshot.saved = Some(result);
        self.snapshot.phase = Phase::Saved;
        Ok(())
    }
    fn run(&mut self) -> Result<()> {
        if self.plan.mode.camera() {
            self.cam = Some(if matches!(self.source, Input::Device) && !cfg!(test) {
                crate::camera::start(self.plan.clone())?
            } else {
                Reader::start(&self.source, &self.plan, false)?
            });
        } else {
            self.begin()?
        }
        loop {
            if self.abort.load(Ordering::Acquire) {
                self.snapshot = Snapshot::default();
                // Closed without an answer, such as when the session ends: saved at the next start.
                if !self.discard.load(Ordering::Acquire) {
                    self.draft.take().and_then(Draft::recover);
                }
                return Ok(());
            }
            if self.snapshot.phase.active() && self.checked.elapsed() >= DISK_CHECK {
                self.checked = Instant::now();
                if take::disk_low(&self.dir) {
                    self.snapshot.stopped = Some(Problem::Storage);
                    return self.finish();
                }
            }
            let prior_phase = self.snapshot.phase;
            // Apply queued transport requests before consuming the next input packet.
            let mut progress = false;
            for _ in 0..COMMAND_CAPACITY {
                let Ok(cmd) = self.rx.try_recv() else { break };
                progress = true;
                match (cmd, self.snapshot.phase) {
                    (Control::Blur(on), Phase::Preview) => {
                        self.plan.prefs.blur = on;
                        if !on {
                            self.filter = None;
                        }
                        self.snapshot.phase = Phase::Opening;
                        self.publish();
                    }
                    (Control::Shutter { prefs, .. }, Phase::Preview)
                        if self.plan.mode == Mode::Photo =>
                    {
                        self.plan.prefs.photo = prefs.photo;
                        self.draft = Some(Draft::new(&self.dir, self.plan.clone())?);
                        return self.finish();
                    }
                    (Control::Shutter { microphone, prefs }, Phase::Preview) => {
                        // Mic opt-in belongs to the shutter, not the preview.
                        self.plan.video_mic = microphone;
                        self.plan.prefs.video = prefs.video;
                        self.plan.prefs.microphone = prefs.microphone;
                        self.begin()?
                    }
                    (Control::Pause, Phase::Recording) => {
                        self.snapshot.phase = Phase::Paused;
                    }
                    (Control::Resume, Phase::Paused) => {
                        if self.snapshot.mic_lost {
                            let Some(connected) = pipeline::microphones() else {
                                continue;
                            };
                            if pipeline::require_microphone(
                                self.plan.prefs.microphone.as_ref(),
                                &connected,
                            )
                            .is_err()
                            {
                                continue;
                            }
                            let Ok(mic) = Reader::start(&self.source, &self.plan, true) else {
                                continue;
                            };
                            self.mic = Some(mic);
                            self.snapshot.mic_lost = false;
                        }
                        self.draft.as_mut().ok_or(Problem::Empty)?.resume();
                        self.snapshot.phase = Phase::Recording;
                    }
                    (Control::Save, phase) if phase.active() => return self.finish(),
                    _ => {}
                }
            }
            let mut changed = false;
            while let Some(route) = self.mic.as_ref().and_then(Reader::route) {
                progress = true;
                let draft = self.draft.as_mut().ok_or(Problem::Empty)?;
                match route {
                    Route::Changed => {
                        self.sure.get_or_insert(draft.samples());
                    }
                    Route::Kept => self.sure = None,
                    Route::Lost => {
                        if self.plan.prefs.microphone.is_some() {
                            self.lost_microphone()?;
                            break;
                        }
                        draft.cut(self.sure.take().unwrap_or(draft.samples()))?;
                        self.snapshot.ms = draft.duration();
                        return Err(Problem::Disconnected);
                    }
                }
            }
            let pcm = match self.mic.as_mut().map(Reader::next).transpose() {
                Err(Problem::Disconnected | Problem::Timeout)
                    if self.plan.prefs.microphone.is_some() && self.snapshot.phase.active() =>
                {
                    self.lost_microphone()?;
                    continue;
                }
                result => result?.flatten(),
            };
            if let Some(pcm) = pcm {
                progress = true;
                if self.snapshot.phase != Phase::Paused && self.sure.is_none() {
                    let draft = self.draft.as_mut().ok_or(Problem::Empty)?;
                    draft.audio(&pcm)?;
                    self.heard |= pcm.iter().any(|byte| *byte != 0);
                    self.snapshot.no_sound = !self.heard && draft.samples() >= NO_SOUND_AFTER;
                    if self.plan.mode == Mode::Voice {
                        self.snapshot.signal(&pcm);
                        self.snapshot.phase = Phase::Recording;
                        self.snapshot.ms = draft.duration();
                        // Retain every 50 ms peak but publish the waveform at 10 Hz.
                        changed = self.snapshot.ms % 100 == 50;
                    } else if self.snapshot.wave.is_empty() {
                        // The first audio block arms dual-input video.
                        self.snapshot.signal(&pcm);
                    }
                }
            }
            if let Some(cam) = &mut self.cam
                && !cam.cameras.is_empty()
            {
                self.snapshot.cameras = std::mem::take(&mut cam.cameras);
            }
            if let Some(cam) = &mut self.cam
                && let Some(mut px) = cam.next()?
            {
                progress = true;
                let paused = self.snapshot.phase == Phase::Paused;
                let visible = self.visible.load(Ordering::Acquire);
                let encode = self.draft.is_some()
                    && !paused
                    && self.sure.is_none()
                    && (!self.plan.microphone() || !self.snapshot.wave.is_empty());
                let opening = self.snapshot.phase == Phase::Opening;
                let first = opening && (encode || self.draft.is_none());
                let needs_preview =
                    first || (visible && self.preview.take(Instant::now(), paused, false));
                if first {
                    self.preview.take(Instant::now(), paused, true);
                }
                if encode || needs_preview {
                    if self.plan.prefs.blur {
                        let filter = self
                            .filter
                            .get_or_insert_with(|| focus::Filter::new(self.plan.prefs.resolution));
                        filter.apply(&mut px);
                    }
                    let px = bytes::Bytes::from_owner(px);
                    if let Some(draft) = self.draft.as_mut() {
                        if encode {
                            draft.frame(&px)?;
                            self.snapshot.phase = Phase::Recording;
                            self.snapshot.ms = draft.duration();
                        }
                    } else {
                        self.snapshot.phase = Phase::Preview;
                    }
                    if needs_preview {
                        self.snapshot.blurred = self.plan.prefs.blur;
                        let (w, h) = self.plan.prefs.resolution.dims();
                        self.snapshot.image = Some(Handle::from_rgba(w, h, px));
                        changed = true;
                    }
                }
            }
            if self.snapshot.phase != prior_phase
                || (changed && self.visible.load(Ordering::Acquire))
            {
                self.publish();
            }
            if !progress {
                // Data and commands wake the worker; this timeout only catches stalls.
                let wait = self
                    .cam
                    .iter()
                    .chain(self.mic.iter())
                    .filter_map(Reader::until_timeout)
                    .min();
                if let Some(wait) = wait {
                    thread::park_timeout(wait);
                } else {
                    thread::park();
                }
            }
        }
    }
}
