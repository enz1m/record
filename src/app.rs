use crate::{
    model::*,
    pipeline::Input,
    session::{Control, Session},
    take,
};
use enzui_core::{
    portal::inhibit::{InhibitKinds, Inhibitor},
    theme_file::integration::{ThemeEvent, ThemeIntegration},
};
use enzui_widgets::{single_instance::SingleInstance, title_bar_gesture::WindowCommand};
use iced::futures::StreamExt;
use iced::{
    Size, Subscription, Task,
    keyboard::{Key, key::Named},
    window,
};
use std::path::PathBuf;
pub const MIN: Size = Size::new(320., 342.);
pub const WINDOW: Size = Size::new(528., 548.);
pub fn size(_: Mode) -> Size {
    WINDOW
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sheet {
    #[default]
    Main,
    Recent,
    Transcript,
    Help,
    Confirm,
}
#[derive(Clone, Debug)]
pub enum Msg {
    AppAbout(enzui_widgets::about_dialog::AboutAction),
    Capture(u64),
    #[cfg(test)]
    Tick,
    Resize(Size),
    Close,
    Window(WindowCommand),
    Activate,
    Theme(Box<ThemeEvent>),
    Menu,
    Dismiss,
    Activity,
    Idle,
    Fullscreen,
    Reduce,
    Key(Key, bool),
    Mode(usize),
    Primary,
    Pause,
    Cancel,
    Discard,
    Keep,
    Back,
    Sheet(Sheet),
    Photo(Photo),
    Resolution(Resolution),
    Video(Video),
    Audio(Audio),
    Camera(Source),
    /// `None` follows the system default.
    Microphone(Option<Source>),
    Microphones(Option<Vec<Source>>),
    /// Records with the system default instead of a microphone that is gone.
    UseDefaultMicrophone,
    Options,
    CloseOptions,
    Blur,
    Mic,
    Open(usize),
    Reveal,
    Recovery,
    OpenFailed,
    ShowTranscript(usize),
    Transcribe,
    CopyTranscript,
    Speech(u64, crate::speech::Reply),
    LeftBehind(Vec<Take>),
    CameraIdle(u64),
}
pub(crate) fn focus(id: &'static str) -> Task<Msg> {
    iced::advanced::widget::operate(enzui_core::focus::focus_and_reveal_id(
        iced::advanced::widget::Id::new(id),
    ))
}
/// The focus scope of the options beside the shutter.
pub(crate) const OPTIONS: &str = "record-options";
pub struct Record {
    desktop: SingleInstance,
    pub themes: ThemeIntegration,
    path: Option<PathBuf>,
    pub(crate) session: Option<Session>,
    pub(crate) session_mode: Option<Mode>,
    arming: bool,
    pub mode: Mode,
    pub window: Size,
    pub sheet: Sheet,
    pub prefs: Prefs,
    pub mic: bool,
    pub snapshot: Snapshot,
    pub recent: Vec<Take>,
    pub(crate) speech: crate::speech::Speech,
    pub about_open: bool,
    pub menu: bool,
    pub options: bool,
    pub cameras: Vec<Source>,
    /// `None` until the sound server has listed them.
    pub microphones: Option<Vec<Source>>,
    pub chrome: bool,
    pub fullscreen: bool,
    pub reduced: bool,
    pub notice: Option<String>,
    pub quitting: bool,
    pub(crate) camera_idle: u64,
    camera_visible: bool,
    /// Holds off automatic suspend during a recording.
    awake: Inhibitor,
    #[cfg(test)]
    pub substitute: Option<(Input, PathBuf)>,
}
impl Record {
    pub fn new(
        desktop: SingleInstance,
        dark: Option<bool>,
        reduced: bool,
        mode: Mode,
    ) -> (Self, Task<Msg>) {
        let (mut themes, task) = ThemeIntegration::boot();
        if let Some(dark) = dark {
            themes.set_mode_override(Some(if dark {
                enzui_theme::EnzThemeMode::Dark
            } else {
                enzui_theme::EnzThemeMode::Light
            }));
        }
        let path = if cfg!(test) {
            None
        } else {
            dirs::state_dir()
                .or_else(dirs::data_local_dir)
                .map(|d| d.join("enzim-record/settings.json"))
        };
        let prefs = path
            .as_deref()
            .and_then(Prefs::read)
            .unwrap_or_default()
            .for_runtime(sandboxed());
        let localizer = enzui_core::localization::current();
        let app = Self {
            desktop,
            themes,
            path,
            session: None,
            session_mode: None,
            arming: false,
            mode,
            window: size(mode),
            sheet: Sheet::Main,
            prefs,
            mic: false,
            snapshot: Snapshot::default(),
            recent: Vec::new(),
            speech: Default::default(),
            about_open: false,
            menu: false,
            options: false,
            cameras: Vec::new(),
            microphones: None,
            chrome: true,
            fullscreen: false,
            reduced,
            notice: None,
            quitting: false,
            camera_idle: 0,
            camera_visible: true,
            awake: Inhibitor::new(InhibitKinds::SUSPEND, crate::i18n::tr("record-recording")),
            #[cfg(test)]
            substitute: None,
        };
        let microphones = app.probe_microphones();
        (
            app,
            Task::batch([
                microphones,
                task.map(|e| Msg::Theme(Box::new(e))),
                if cfg!(test) {
                    Task::none()
                } else {
                    Task::perform(
                        async {
                            tokio::task::spawn_blocking(move || {
                                localizer.scope(take::save_left_behind)
                            })
                            .await
                        },
                        |takes| Msg::LeftBehind(takes.unwrap_or_default()),
                    )
                },
            ]),
        )
    }
    pub fn theme(&self) -> iced::Theme {
        self.themes.iced_theme()
    }
    pub fn reduce(&self) -> bool {
        self.reduced || self.themes.theme().motion.reduced_motion
    }
    pub fn phase(&self) -> Phase {
        self.snapshot.phase
    }
    /// The camera is starting again with another setting; the last picture
    /// stays up meanwhile.
    pub fn adjusting(&self) -> bool {
        self.phase() == Phase::Opening && !self.arming && self.snapshot.image.is_some()
    }
    pub fn overlay(&self) -> bool {
        self.mode.camera() && self.sheet == Sheet::Main && self.snapshot.image.is_some()
    }
    pub fn shown(&self) -> bool {
        self.chrome
            || !self.overlay()
            || self.menu
            || self.options
            || self.reduce()
            || self.phase().terminal()
    }
    pub fn subscription(&self) -> Subscription<Msg> {
        Subscription::batch([
            self.themes.subscription().map(|e| Msg::Theme(Box::new(e))),
            self.desktop.subscription(|_| Msg::Activate),
            if self.camera_idle != 0 {
                let id = self.camera_idle;
                Subscription::run_with(id, |id| {
                    let id = *id;
                    iced::futures::stream::once(tokio::time::sleep(std::time::Duration::from_secs(
                        30,
                    )))
                    .map(move |_| Msg::CameraIdle(id))
                })
            } else {
                Subscription::none()
            },
            iced::event::listen_with(events),
            self.session
                .as_ref()
                .map_or_else(Subscription::none, |s| s.events().subscription()),
        ])
    }
    fn start(&mut self) {
        self.speech.clear();
        let plan = Plan {
            mode: self.mode,
            prefs: self.prefs.clone(),
            video_mic: self.mic,
        };
        #[cfg(test)]
        let sub = self.substitute.clone();
        #[cfg(not(test))]
        let sub: Option<(Input, PathBuf)> = None;
        let inputs = sub.map_or_else(
            || take::directory(self.mode).map(|d| (Input::Device, d)),
            Ok,
        );
        self.snapshot = Snapshot::default();
        self.notice = None;
        match inputs.and_then(|(input, dir)| Session::start(plan, input, dir)) {
            Ok(s) => {
                s.visible(self.window.width > 0. && self.window.height > 0.);
                self.session = Some(s);
                self.session_mode = Some(self.mode);
                self.snapshot.phase = Phase::Opening
            }
            Err(e) => {
                self.snapshot.problem = Some(e);
                self.snapshot.phase = Phase::Error
            }
        }
    }
    fn stop(&mut self) {
        self.speech.clear();
        self.arming = false;
        if let Some(session) = self.session.take() {
            session.cancel()
        }
        self.session_mode = None;
        self.awake.set(false);
        self.snapshot = Snapshot::default();
        self.camera_idle = 0;
        self.camera_visible = false;
        self.chrome = true;
        self.notice = None;
        self.mic = false;
    }
    fn signal(&mut self, c: Control) -> bool {
        if !self.session.as_ref().is_some_and(|s| s.send(c.clone())) {
            self.notice = Some(crate::i18n::tr("record-wait-action"));
            return false;
        }
        match c {
            Control::Shutter { .. } => {
                self.arming = true;
                self.snapshot.phase = Phase::Opening;
            }
            Control::Save => {
                self.sheet = Sheet::Main;
                self.snapshot.phase = Phase::Saving;
            }
            _ => {}
        }
        true
    }
    /// Reopens a live preview so a new camera or size shows at once.
    fn restart(&mut self) {
        if self.phase() != Phase::Preview && !self.adjusting() {
            return;
        }
        let (image, mic) = (self.snapshot.image.take(), self.mic);
        let idle = self.camera_idle != 0;
        self.stop();
        if idle {
            return;
        }
        self.start();
        self.snapshot.image = image;
        self.mic = mic;
        self.camera_visible = true;
    }
    fn poll(&mut self) -> Task<Msg> {
        if let Some(s) = &self.session {
            let last = (self.phase() == Phase::Opening && !self.arming)
                .then(|| self.snapshot.image.clone())
                .flatten();
            // Stale snapshots cannot reopen transport or change the shutter's Mic choice.
            let idle = self.session.as_ref().map(|s| s.events().id());
            let saving = self.phase() == Phase::Saving;
            s.read(&mut self.snapshot);
            if self.snapshot.phase == Phase::Opening && self.snapshot.image.is_none() {
                self.snapshot.image = last;
            }
            if !self.snapshot.cameras.is_empty() {
                self.cameras.clone_from(&self.snapshot.cameras);
            }
            if saving && self.snapshot.phase.active() {
                self.snapshot.phase = Phase::Saving;
            } else if self.snapshot.phase == Phase::Preview
                && (self.arming || self.snapshot.blurred != self.prefs.blur)
            {
                self.snapshot.phase = Phase::Opening;
            } else if self.snapshot.phase != Phase::Opening {
                self.arming = false;
            }
            if self.phase().terminal() {
                if idle == Some(self.camera_idle) {
                    self.camera_idle = 0;
                }
                self.camera_visible = false;
                self.session.take();
                self.session_mode = None;
                self.chrome = true;
                self.sheet = Sheet::Main;
                self.options = false;
                self.mic = false;
                if let Some(t) = &self.snapshot.saved {
                    self.notice = self.snapshot.stopped.or(t.problem).map(|p| match p {
                        Problem::Storage => crate::i18n::tr("record-stopped-disk"),
                        Problem::Encoder => p.title(),
                        _ => crate::i18n::tr("record-stopped"),
                    });
                    self.recent.insert(0, t.clone());
                    self.recent.truncate(8);
                    if self.quitting {
                        return iced::exit();
                    }
                    if t.voice.is_some() {
                        return self.probe_speech();
                    }
                }
                self.quitting = false;
            }
        }
        Task::none()
    }
    fn confirm(&mut self, exit: bool) -> Task<Msg> {
        // Also pause a queued resume that has not reached the UI yet.
        if self.sheet != Sheet::Confirm && !self.signal(Control::Pause) {
            return Task::none();
        }
        self.quitting = exit;
        self.options = false;
        self.camera_visible(false);
        self.sheet = Sheet::Confirm;
        self.chrome = true;
        focus("keep")
    }
    fn open(&self, path: Option<PathBuf>) -> Task<Msg> {
        let Some(path) = path.filter(|p| {
            p.is_absolute() && std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() || m.is_file())
        }) else {
            return Task::done(Msg::OpenFailed);
        };
        if cfg!(test) {
            return Task::none();
        }
        Task::perform(
            async move {
                let (tx, rx) = iced::futures::channel::oneshot::channel();
                let _ = std::thread::Builder::new()
                    .name("record-open".into())
                    .spawn(move || {
                        let ok = std::process::Command::new("/usr/bin/xdg-open")
                            .arg(path)
                            .status()
                            .is_ok_and(|s| s.success());
                        let _ = tx.send(ok);
                    });
                rx.await.unwrap_or(false)
            },
            |ok| if ok { Msg::Activity } else { Msg::OpenFailed },
        )
    }
    fn probe_microphones(&self) -> Task<Msg> {
        if cfg!(test) || self.mode == Mode::Photo {
            return Task::none();
        }
        Task::perform(
            async { tokio::task::spawn_blocking(crate::pipeline::microphones).await },
            |found| Msg::Microphones(found.unwrap_or_default()),
        )
    }
    fn private_pref(&mut self) {
        if self
            .path
            .as_deref()
            .is_some_and(|p| self.prefs.save(p).is_err())
        {
            self.notice = Some(crate::i18n::tr("record-settings-session"))
        }
    }
    fn camera_visible(&mut self, visible: bool) {
        self.camera_visible = visible;
        if let Some(s) = &self.session {
            s.visible(visible)
        }
        self.camera_idle = if !visible && self.phase() == Phase::Preview {
            self.session.as_ref().map_or(0, |s| {
                if self.camera_idle != 0 {
                    self.camera_idle
                } else {
                    s.events().id()
                }
            })
        } else {
            0
        };
    }
    fn sync_camera_visibility(&mut self, main: bool) {
        self.camera_visible(
            main && self.mode.camera() && self.window.width > 0. && self.window.height > 0.,
        );
    }
    fn switch(&mut self, mode: Mode) -> Task<Msg> {
        if mode == self.mode && self.sheet == Sheet::Main {
            return Task::none();
        }
        if !mode.camera() && self.phase() == Phase::Preview {
            self.camera_visible(false);
            self.mode = mode;
            self.sheet = Sheet::Main;
            self.mic = false;
            return Task::none();
        }
        if mode.camera() && self.session_mode == Some(mode) {
            self.mode = mode;
            self.sheet = Sheet::Main;
            self.mic = false;
            self.camera_visible(self.window.width > 0. && self.window.height > 0.);
            return Task::none();
        }
        if mode.camera() && self.session_mode.is_some() {
            self.stop();
            self.mode = mode;
            self.sheet = Sheet::Main;
            self.mic = false;
            self.start();
            return Task::none();
        }
        self.stop();
        self.sheet = Sheet::Main;
        self.mode = mode;
        self.mic = false;
        Task::none()
    }
    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        #[cfg(test)]
        if matches!(msg, Msg::Tick) {
            return self.poll();
        }
        if let Msg::Speech(id, reply) = msg {
            self.receive_speech(id, reply);
            return Task::none();
        }
        if !matches!(
            msg,
            Msg::Capture(_)
                | Msg::Theme(_)
                | Msg::Resize(_)
                | Msg::Idle
                | Msg::Activity
                | Msg::Key(..)
                | Msg::Menu
        ) {
            self.menu = false
        }
        let phase = self.phase();
        let main = self.sheet == Sheet::Main;
        let changeable = !phase.active() && !phase.busy();
        let options = self.options && (changeable || self.adjusting());
        if matches!(
            msg,
            Msg::Mode(_) | Msg::Primary | Msg::Cancel | Msg::Sheet(_) | Msg::Menu
        ) {
            self.options = false
        }
        let mut persist = false;
        match msg {
            Msg::Capture(id) if self.session.as_ref().is_some_and(|s| s.events().id() == id) => {
                let task = self.poll();
                self.awake
                    .set(!cfg!(test) && (self.phase().active() || self.phase() == Phase::Saving));
                return task;
            }
            Msg::Activate => return self.desktop.drain(None).1,
            Msg::Theme(e) => return self.themes.update(*e).map(|e| Msg::Theme(Box::new(e))),
            Msg::Resize(size) => {
                self.window = size;
                self.sync_camera_visibility(main);
            }
            Msg::CameraIdle(id)
                if id != 0
                    && id == self.camera_idle
                    && !self.camera_visible
                    && self.phase() == Phase::Preview
                    && self.session.as_ref().is_some_and(|s| s.events().id() == id) =>
            {
                self.stop()
            }
            Msg::CameraIdle(_) => {}
            Msg::Activity => self.chrome = true,
            Msg::Idle if self.overlay() && !self.menu && !self.options => self.chrome = false,
            Msg::AppAbout(event) => {
                self.menu = false;
                return event.update(&mut self.about_open);
            }
            Msg::Menu => {
                self.menu = !self.menu;
                self.chrome = true
            }
            Msg::Dismiss => self.menu = false,
            Msg::Window(WindowCommand::Close) | Msg::Close => {
                if phase.active() {
                    return self.confirm(true);
                }
                if phase == Phase::Saving {
                    self.quitting = true;
                    return Task::none();
                }
                self.stop();
                return iced::exit();
            }
            Msg::Window(c) => {
                return window::latest()
                    .then(move |id| id.map_or_else(Task::none, |id| c.into_task(id)));
            }
            Msg::Fullscreen => {
                self.fullscreen = !self.fullscreen;
                self.chrome = true;
                let full = self.fullscreen;
                return window::latest().then(move |id| {
                    id.map_or_else(Task::none, |id| {
                        window::set_mode(
                            id,
                            if full {
                                window::Mode::Fullscreen
                            } else {
                                window::Mode::Windowed
                            },
                        )
                    })
                });
            }
            Msg::Key(..) if self.about_open => return Task::none(),
            Msg::Key(key, ctrl) => {
                self.chrome = true;
                if let Some(next) = self.shortcut(key, ctrl) {
                    return self.update(next);
                }
            }
            Msg::Mode(i) if changeable && main => {
                if let Some(mode) = Mode::from_tab(i) {
                    let switch = self.switch(mode);
                    return Task::batch([switch, self.probe_microphones()]);
                }
            }
            Msg::Primary if main => match (self.mode, phase, self.session_mode) {
                (_, Phase::Saved, _) => self.stop(),
                (_, Phase::Off | Phase::Error, _) | (_, Phase::Preview, None) => self.start(),
                (Mode::Photo | Mode::Video, Phase::Preview, Some(mode)) if mode == self.mode => {
                    self.signal(Control::Shutter {
                        microphone: self.mode == Mode::Video && self.mic,
                        prefs: Box::new(self.prefs.clone()),
                    });
                }
                (Mode::Voice, Phase::Preview, Some(mode)) if mode.camera() => {
                    self.stop();
                    self.start();
                }
                (Mode::Photo | Mode::Video, Phase::Preview, _) => {
                    self.stop();
                    self.start();
                }
                (_, Phase::Recording | Phase::Paused, Some(mode)) if mode == self.mode => {
                    self.signal(Control::Save);
                }
                _ => {}
            },
            Msg::Primary if self.sheet == Sheet::Confirm && phase.active() => {
                self.signal(Control::Save);
            }
            Msg::Pause if phase.active() && main => {
                self.signal(if phase == Phase::Paused {
                    Control::Resume
                } else {
                    Control::Pause
                });
            }
            Msg::Cancel if main && phase != Phase::Saving => {
                if phase.active() {
                    return self.confirm(false);
                }
                self.stop()
            }
            Msg::Discard if self.sheet == Sheet::Confirm => {
                self.stop();
                self.sheet = Sheet::Main;
                if self.quitting {
                    return iced::exit();
                }
            }
            Msg::ShowTranscript(index) => return self.show_transcript(index),
            Msg::Transcribe => return self.run_transcript(),
            Msg::CopyTranscript if self.sheet == Sheet::Transcript => {
                if let crate::speech::Page::Ready(t) = &self.speech.page {
                    let id = self.speech.generation;
                    return iced::clipboard::write(t.plain().to_owned())
                        .map(move |r| Msg::Speech(id, crate::speech::Reply::Copied(r.is_ok())));
                }
            }
            Msg::Back if self.sheet == Sheet::Transcript => return self.back_from_transcript(),
            Msg::Back | Msg::Keep if !main => {
                self.sync_camera_visibility(true);
                self.sheet = Sheet::Main;
                self.quitting = false;
                self.chrome = true;
                return focus("primary");
            }
            Msg::Sheet(s) if changeable && s != Sheet::Confirm && s != Sheet::Transcript => {
                if self.sheet == Sheet::Transcript {
                    self.speech.retire()
                }
                if phase == Phase::Preview {
                    self.camera_visible(false);
                }
                self.sheet = s;
                self.chrome = true;
                if s == Sheet::Recent && self.mode == Mode::Voice {
                    return Task::batch([focus("done"), self.probe_speech()]);
                }
                return focus("done");
            }
            Msg::Options if self.options => {
                self.options = false;
                return focus("options");
            }
            Msg::Options if changeable => {
                let closing = !main;
                if closing {
                    self.speech.retire();
                    self.sheet = Sheet::Main;
                    self.sync_camera_visibility(true);
                }
                self.options = true;
                self.chrome = true;
                return Task::batch([
                    iced::advanced::widget::operate(enzui_widgets::popover::focus_operation(
                        iced::advanced::widget::Id::new(OPTIONS),
                    )),
                    self.probe_microphones(),
                ]);
            }
            Msg::CloseOptions if self.options => {
                self.options = false;
                return focus("options");
            }
            Msg::Microphones(found) => self.microphones = found,
            Msg::Resolution(v) if options => {
                self.prefs.resolution = v;
                self.restart();
                persist = true
            }
            Msg::Photo(v) if options => {
                self.prefs.photo = v;
                persist = true
            }
            Msg::Video(v) if options => {
                self.prefs.video = v;
                persist = true
            }
            Msg::Audio(v) if options => {
                self.prefs.audio = v;
                persist = true
            }
            Msg::Camera(source) if options => {
                self.prefs.camera = Some(source);
                self.restart();
                persist = true
            }
            Msg::Microphone(source)
                if options || (changeable && main && self.mode == Mode::Voice) =>
            {
                self.prefs.microphone = source;
                persist = true
            }
            Msg::UseDefaultMicrophone if self.snapshot.problem == Some(Problem::MicGone) => {
                self.prefs.microphone = None;
                self.start();
                // The camera reopens with the microphone still included.
                self.mic = self.mode == Mode::Video;
                persist = true
            }
            Msg::Reduce => {
                self.reduced = !self.reduced;
                self.chrome = true
            }
            Msg::Blur
                if changeable
                    && (self.options || main && self.mode.camera() && phase == Phase::Preview) =>
            {
                self.prefs.blur = !self.prefs.blur;
                persist = true;
                if phase == Phase::Preview {
                    // Wait for a frame with the selected effect before allowing the shutter.
                    if self
                        .session
                        .as_ref()
                        .is_some_and(|s| s.send(Control::Blur(self.prefs.blur)))
                    {
                        self.snapshot.phase = Phase::Opening;
                    } else {
                        self.prefs.blur = !self.prefs.blur;
                        self.notice = Some(crate::i18n::tr("record-wait-action"));
                        persist = false;
                    }
                }
            }
            Msg::Mic if self.mode == Mode::Video && phase == Phase::Preview => self.mic = !self.mic,
            Msg::Open(i) if changeable => {
                return self.open(self.recent.get(i).map(|t| t.path.clone()));
            }
            Msg::Reveal if changeable => {
                return self.open(
                    self.snapshot
                        .saved
                        .as_ref()
                        .and_then(|t| t.path.parent().map(PathBuf::from)),
                );
            }
            Msg::Recovery if phase == Phase::Error => {
                return self.open(self.snapshot.recovery.clone());
            }
            Msg::LeftBehind(takes) => {
                for take in takes {
                    if self.session.is_none() && main {
                        self.mode = take.mode;
                        self.snapshot.phase = Phase::Saved;
                        self.snapshot.ms = take.duration;
                        self.snapshot.saved = Some(take.clone());
                        self.notice = Some(crate::i18n::tr("record-stopped"));
                    }
                    self.recent.insert(0, take);
                }
                self.recent.truncate(8);
            }
            Msg::OpenFailed => self.notice = Some(crate::i18n::tr("record-open-failed")),
            _ => {}
        }
        if persist {
            self.private_pref()
        }
        Task::none()
    }
    pub fn shortcut(&self, key: Key, ctrl: bool) -> Option<Msg> {
        let k = key.as_ref();
        if self.options && !ctrl {
            return matches!(k, Key::Named(Named::Escape)).then_some(Msg::CloseOptions);
        }
        if self.menu {
            return matches!(k, Key::Named(Named::Escape)).then_some(Msg::Dismiss);
        }
        if ctrl {
            return match k {
                Key::Character("1") => Some(Msg::Mode(0)),
                Key::Character("2") => Some(Msg::Mode(1)),
                Key::Character("3") => Some(Msg::Mode(2)),
                Key::Character(",") => Some(Msg::Options),
                Key::Character("q") => Some(Msg::Close),
                Key::Character("o") => Some(Msg::Sheet(Sheet::Recent)),
                _ => None,
            };
        }
        match k {
            Key::Named(Named::Escape) if self.sheet != Sheet::Main => Some(Msg::Back),
            Key::Named(Named::Escape) if self.fullscreen => Some(Msg::Fullscreen),
            Key::Named(Named::F11) => Some(Msg::Fullscreen),
            Key::Named(Named::Escape) if !self.phase().terminal() => Some(Msg::Cancel),
            Key::Named(Named::Space) if self.sheet == Sheet::Main => Some(Msg::Primary),
            Key::Character("p") => Some(Msg::Pause),
            Key::Character("b") => Some(Msg::Blur),
            _ => None,
        }
    }
}
fn events(event: iced::Event, status: iced::event::Status, _: window::Id) -> Option<Msg> {
    match event {
        iced::Event::Window(window::Event::Resized(s)) => Some(Msg::Resize(s)),
        iced::Event::Window(window::Event::CloseRequested) => Some(Msg::Close),
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key,
            modifiers,
            repeat: false,
            ..
        }) if !modifiers.alt() && !modifiers.logo() => {
            if status == iced::event::Status::Ignored || modifiers.control() {
                Some(Msg::Key(key, modifiers.control()))
            } else {
                Some(Msg::Activity)
            }
        }
        _ => None,
    }
}
