//! The same view function serves the Wayland app and offscreen native tests.
use crate::{
    app::{Msg, Record, Sheet},
    model::*,
};
use enzui_widgets::{
    action_bar::ActionItem,
    activity_pulse::enz_activity_pulse,
    app_shell::{ShellLayout, ShellTokens, enz_app_shell},
    button::{
        ButtonIconPosition, ButtonKind as Kind, ButtonSize, ButtonSizeTokens, ButtonTokens,
        enz_button,
    },
    icon::enz_icon,
    scroll_view::enz_scroll_view,
    text_field::TextFieldSize,
    theme_lookup::palette,
    title_bar::enz_title_bar,
    view_switcher::{SwitcherPage, enz_view_switcher},
};
use iced::advanced::widget::Id;
use iced::widget::{
    Space, canvas,
    canvas::{Frame, Geometry},
    column, container, image, row, stack, text,
};
use iced::{
    Alignment, Color, ContentFit, Element, Fill, Font, Length, Point, Rectangle, Renderer, Size,
    Theme, font, mouse,
};
use std::time::Duration;
type El<'a> = Element<'a, Msg>;
fn red() -> Color {
    Color::from_rgb8(211, 40, 58)
}
fn heading<'a>(s: impl Into<String>, size: f32) -> El<'a> {
    text(s.into())
        .size(size)
        .font(Font {
            weight: font::Weight::Semibold,
            ..Font::default()
        })
        .wrapping(text::Wrapping::None)
        .ellipsis(text::Ellipsis::End)
        .into()
}
fn muted<'a>(s: impl Into<String>) -> El<'a> {
    text(s.into())
        .size(13)
        .style(|t| text::Style {
            color: Some(palette(t).text_muted),
        })
        .into()
}
fn action<'a>(label: impl Into<String>, id: &'static str, msg: Msg, kind: Kind) -> El<'a> {
    enz_button(label.into(), msg)
        .id(Id::new(id))
        .kind(kind)
        .size(ButtonSize::Xl)
        .into_element()
}
fn round<'a>(
    a: &Record,
    id: &'static str,
    icon: &str,
    label: &str,
    msg: Msg,
    big: bool,
    accent: bool,
) -> El<'a> {
    let overlay = a.overlay();
    let diameter = if big {
        if a.window.height < 390. { 52. } else { 60. }
    } else {
        42.
    };
    let dark = Color::from_rgba8(23, 25, 31, 0.80);
    let mut t = ButtonTokens::from_palette(&palette(&a.theme()));
    let k = if accent && id == "blur" {
        Kind::Accent
    } else if accent {
        t.accent_bg = red();
        t.accent_hover_bg = Color::from_rgb8(231, 49, 63);
        t.accent_pressed_bg = Color::from_rgb8(178, 23, 40);
        t.accent_fg = Color::WHITE;
        t.accent_pressed_fg = Color::WHITE;
        t.accent_hover_fg = Color::WHITE;
        Kind::Accent
    } else if overlay {
        t.primary_bg = if big { Color::WHITE } else { dark };
        t.primary_hover_bg = if big {
            Color::from_rgb8(237, 241, 250)
        } else {
            Color::from_rgb8(44, 47, 57)
        };
        t.primary_pressed_bg = t.primary_hover_bg;
        t.primary_fg = if big { dark } else { Color::WHITE };
        t.primary_border = Color::from_rgba8(255, 255, 255, 0.45);
        Kind::Primary
    } else {
        Kind::Quiet
    };
    let geometry = ButtonSizeTokens {
        height: diameter,
        radius: diameter / 2.,
        padding_x: 0.,
        icon_size: if big { 25. } else { 20. },
        ..ButtonSize::Xl.tokens()
    };
    enz_button(label, msg)
        .kind(k)
        .icon(icon)
        .icon_position(ButtonIconPosition::Only)
        .aria_label(label)
        .tooltip(label)
        .tokens(t)
        .size_tokens(geometry)
        .width(diameter)
        .min_width(0.)
        .id(Id::new(id))
        .into_element()
}
fn surface<'a>(content: impl Into<El<'a>>, r: f32) -> El<'a> {
    container(content)
        .style(move |t| container::Style {
            background: Some(
                Color {
                    a: 0.97,
                    ..palette(t).surface
                }
                .into(),
            ),
            border: iced::border::rounded(r),
            ..Default::default()
        })
        .into()
}
fn tabs<'a>(a: &Record) -> El<'a> {
    let entries = [
        ("photo", "Photo", "camera"),
        ("video", "Video", "video"),
        ("voice", "Voice", "mic"),
    ];
    let pages = entries
        .iter()
        .map(|(id, name, icon)| {
            let p = SwitcherPage::new(*id, *name);
            if a.window.width >= 352. {
                p.with_icon(*icon)
            } else {
                p
            }
        })
        .collect();
    let strip = enz_view_switcher(pages, a.mode.index(), Msg::Mode)
        .stretch(true)
        .size(TextFieldSize::Sm)
        .tab_id_prefix("record-mode")
        .aria_label("Recording mode");
    let strip = container(strip)
        .width(Length::Fill.max(356.))
        .padding(if a.overlay() { 4 } else { 0 });
    let content: El<'_> = if a.overlay() {
        surface(strip, 23.)
    } else {
        strip.into()
    };
    container(content).center_x(Fill).into()
}
fn titlebar<'a>(a: &Record) -> El<'a> {
    let mut items = Vec::new();
    if a.phase().active() && a.sheet == Sheet::Main {
        items.push(ActionItem::icon(
            "record.pause",
            "pause",
            if a.phase() == Phase::Paused {
                "Resume"
            } else {
                "Pause"
            },
            Msg::Pause,
        ));
        items.push(ActionItem::icon(
            "record.finish",
            "square",
            "Stop and save",
            Msg::Primary,
        ));
        items.push(ActionItem::icon(
            "record.discard",
            "trash-2",
            "Discard take…",
            Msg::Cancel,
        ));
    } else if !a.phase().busy() && a.sheet == Sheet::Main {
        items.push(ActionItem::icon(
            "record.settings",
            "settings",
            "Settings",
            Msg::Sheet(Sheet::Settings),
        ));
        items.push(ActionItem::icon(
            "record.recent",
            "folder-open",
            "Recent takes",
            Msg::Sheet(Sheet::Recent),
        ));
        items.push(ActionItem::icon(
            "record.keys",
            "keyboard",
            "Keyboard shortcuts",
            Msg::Sheet(Sheet::Help),
        ));
    }
    items.push(ActionItem::icon(
        "record.fullscreen",
        "maximize",
        if a.fullscreen {
            "Leave fullscreen"
        } else {
            "Fullscreen"
        },
        Msg::Fullscreen,
    ));
    enz_title_bar()
        .title("Record")
        .actions(items, Msg::Menu)
        .action_inline_limit(0)
        .overflow_open(a.menu)
        .action_dismiss(Msg::Dismiss)
        .action_menu_id_prefix("record-menu")
        .action_overflow_trigger_id(Id::new("record-overflow"))
        .id("record-titlebar")
        .into_element()
}
fn shell_tokens() -> ShellTokens {
    ShellTokens::default().gap(0.)
}
pub fn root(a: &Record) -> El<'_> {
    let overlay = a.overlay();
    let shell = enz_app_shell(move || body(a))
        .tokens(shell_tokens())
        .layout(if overlay {
            ShellLayout::FloatingTitlebar
        } else {
            ShellLayout::TitlebarContent
        })
        .titlebar(move || titlebar(a))
        .titlebar_scrim(true)
        .chrome_visible(a.shown())
        .fullscreen(a.fullscreen)
        .fullscreen_chrome_visible(true)
        .on_close(Msg::Close)
        .on_window_gesture(Msg::Window)
        .into_element();
    if overlay {
        enz_activity_pulse(shell, Msg::Activity)
            .on_idle(Duration::from_millis(2000), Msg::Idle)
            .into_element()
    } else {
        shell
    }
}
fn body(a: &Record) -> El<'_> {
    if a.sheet != Sheet::Main {
        return sheet(a);
    }
    let phase = a.phase();
    if a.overlay() {
        return camera(a);
    }
    let mut rows = column![].height(Fill).width(Fill).spacing(10);
    if let Some(note) = a.notice {
        rows = rows.push(muted(note))
    }
    if phase == Phase::Off || phase == Phase::Error {
        rows = rows.push(tabs(a))
    }
    let body = if let Some(problem) = a.snapshot.problem {
        failure(a, problem)
    } else if a.mode == Mode::Voice {
        voice(a)
    } else if phase.busy() {
        busy(phase)
    } else {
        camera_off(a)
    };
    container(rows.push(body))
        .width(Fill)
        .height(Fill)
        .padding([12., 15.])
        .into()
}
fn busy<'a>(phase: Phase) -> El<'a> {
    let text = if phase == Phase::Saving {
        "Saving take…"
    } else {
        "Connecting…"
    };
    let mut center = column![heading(text, 18.)]
        .align_x(Alignment::Center)
        .spacing(16);
    if phase == Phase::Opening {
        center = center.push(action("Cancel", "cancel", Msg::Cancel, Kind::Primary))
    }
    container(center).center(Fill).into()
}
fn failure<'a>(a: &Record, e: Problem) -> El<'a> {
    let icon = if a.mode.camera() {
        "camera-off"
    } else {
        "mic-off"
    };
    let mut center = column![
        enz_icon(icon).size(32.).into_element(),
        heading(e.title(), 20.),
        container(muted(e.hint())).center_x(Fill)
    ]
    .spacing(10)
    .align_x(Alignment::Center)
    .width(Length::Fill.max(324.));
    if a.snapshot.recovery.is_some() {
        center = center.push(action(
            "Show recovery folder",
            "recover",
            Msg::Recovery,
            Kind::Primary,
        ))
    }
    center = center.push(
        row![
            action(
                "Settings",
                "settings",
                Msg::Sheet(Sheet::Settings),
                Kind::Primary
            ),
            action("Try again", "primary", Msg::Primary, Kind::Accent)
        ]
        .spacing(10),
    );
    enz_scroll_view(
        container(center)
            .center_x(Fill)
            .height(Length::Shrink.min((a.window.height - 130.).max(0.)))
            .align_y(Alignment::Center),
    )
    .id(Id::new("error-body"))
    .inset_x(
        enzui_theme::text_defaults::scrollbar()
            .normalized()
            .hit_width,
    )
    .into_element()
}
fn camera_off<'a>(a: &Record) -> El<'a> {
    let hint = if a.mode == Mode::Photo {
        "Photo preview · microphone off"
    } else {
        "Video preview · microphone off"
    };
    let content = column![
        enz_icon("camera")
            .size(if a.window.height > 400. { 46. } else { 34. })
            .tint_theme_accent()
            .into_element(),
        heading("Camera off", 22.),
        muted(hint),
        action("Turn on camera", "primary", Msg::Primary, Kind::Accent)
    ]
    .spacing(12)
    .align_x(Alignment::Center);
    surface(container(content).center(Fill), 19.)
}
fn pill<'a>(s: impl Into<String>) -> El<'a> {
    container(
        text(s.into())
            .size(14)
            .font(Font {
                weight: font::Weight::Semibold,
                ..Font::default()
            })
            .color(Color::WHITE),
    )
    .padding([7, 13])
    .style(|_| container::Style {
        background: Some(Color::from_rgba8(18, 21, 29, 0.78).into()),
        border: iced::border::rounded(22.),
        ..Default::default()
    })
    .into()
}
fn status<'a>(a: &Record) -> El<'a> {
    let phase = a.phase();
    if phase.active() {
        let paused = phase == Phase::Paused;
        let mark = if paused { "Paused" } else { "REC" };
        let mic = if a.mic { " · Mic on" } else { " · Silent" };
        let content = row![
            text("●").size(14).color(if paused {
                Color::from_rgb8(255, 196, 75)
            } else {
                Color::from_rgb8(255, 83, 92)
            }),
            text(format!("{mark}  {}{mic}", display_time(a.snapshot.ms)))
                .size(14)
                .color(Color::WHITE)
        ]
        .align_y(Alignment::Center)
        .spacing(6);
        return container(content)
            .id(Id::new("record-indicator"))
            .padding([6, 12])
            .style(|_| container::Style {
                background: Some(Color::from_rgba8(20, 21, 26, 0.84).into()),
                border: iced::border::rounded(22.),
                ..Default::default()
            })
            .into();
    }
    if phase == Phase::Saved {
        return pill(format!("{} saved", a.mode.name()));
    }
    if phase == Phase::Saving {
        return pill("Saving take…");
    }
    if phase == Phase::Opening {
        return pill("Connecting…");
    }
    if a.mode == Mode::Video {
        return enz_button(if a.mic { "Mic on" } else { "Mic off" }, Msg::Mic)
            .icon(if a.mic { "mic" } else { "mic-off" })
            .aria_label(if a.mic {
                "Turn off video audio"
            } else {
                "Include microphone on record"
            })
            .id(Id::new("mic"))
            .size(ButtonSize::Lg)
            .kind(if a.mic { Kind::Accent } else { Kind::Primary })
            .into_element();
    }
    if a.prefs.blur {
        return pill("Center focus");
    }
    Space::new().height(0.).into()
}
fn camera<'a>(a: &Record) -> El<'a> {
    let Some(handle) = a.snapshot.image.clone() else {
        return camera_off(a);
    };
    let picture = image(handle)
        .content_fit(ContentFit::Cover)
        .width(Fill)
        .height(Fill);
    let phase = a.phase();
    let compact = a.window.height < 395.;
    let mut controls = column![]
        .spacing(if compact { 8 } else { 13 })
        .align_x(Alignment::Center)
        .width(Fill);
    if phase == Phase::Preview {
        let photo = a.mode == Mode::Photo;
        let shutter = round(
            a,
            "primary",
            if photo { "camera" } else { "video" },
            if photo {
                "Take photo"
            } else if a.mic {
                "Record video and microphone"
            } else {
                "Record silent video"
            },
            Msg::Primary,
            true,
            !photo,
        );
        controls = controls
            .push(
                row![
                    round(
                        a,
                        "cancel",
                        "camera-off",
                        "Turn off camera",
                        Msg::Cancel,
                        false,
                        false
                    ),
                    shutter,
                    round(
                        a,
                        "blur",
                        if a.prefs.blur { "focus" } else { "aperture" },
                        if a.prefs.blur {
                            "Turn off center-focus blur"
                        } else {
                            "Blur around the center"
                        },
                        Msg::Blur,
                        false,
                        a.prefs.blur
                    )
                ]
                .spacing(23)
                .align_y(Alignment::Center),
            )
            .push(tabs(a));
    } else if phase.active() {
        controls = controls.push(transport(a))
    } else if phase == Phase::Saved {
        controls = controls.push(saved(a))
    } else if phase == Phase::Opening {
        controls = controls.push(action("Cancel", "cancel", Msg::Cancel, Kind::Primary))
    }
    let mut top = column![status(a)].spacing(4).align_x(Alignment::Center);
    if let Some(note) = a.notice {
        top = top.push(pill(note))
    }
    let inset = shell_tokens().titlebar_height + enzui_theme::text_scale::ui_px(16.);
    let chrome = column![top, Space::new().height(Fill), controls]
        .align_x(Alignment::Center)
        .padding(iced::Padding::from([if compact { 12. } else { 19. }, 12.]).top(inset))
        .height(Fill)
        .width(Fill);
    stack![picture, chrome].width(Fill).height(Fill).into()
}
fn transport<'a>(a: &Record) -> El<'a> {
    let paused = a.phase() == Phase::Paused;
    row![
        round(
            a,
            "cancel",
            "trash-2",
            "Discard take…",
            Msg::Cancel,
            false,
            false
        ),
        round(
            a,
            "primary",
            "square",
            "Stop and save",
            Msg::Primary,
            true,
            true
        ),
        round(
            a,
            "pause",
            if paused { "play" } else { "pause" },
            if paused { "Resume" } else { "Pause" },
            Msg::Pause,
            false,
            false
        )
    ]
    .align_y(Alignment::Center)
    .spacing(if a.mode.camera() { 23 } else { 33 })
    .into()
}
fn saved<'a>(a: &Record) -> El<'a> {
    let content = row![
        round(
            a,
            "reveal",
            "folder-open",
            "Show in folder",
            Msg::Reveal,
            false,
            false
        ),
        action(
            if a.mode == Mode::Photo {
                "Open photo"
            } else {
                "Play take"
            },
            "open",
            Msg::Open(0),
            Kind::Accent
        ),
        action("New", "primary", Msg::Primary, Kind::Primary)
    ]
    .align_y(Alignment::Center)
    .spacing(9);
    if a.overlay() {
        surface(container(content).padding([4, 9]), 28.)
    } else {
        content.into()
    }
}

struct Wave<'a> {
    samples: &'a std::collections::VecDeque<f32>,
    paused: bool,
}
impl canvas::Program<Msg> for Wave<'_> {
    type State = ();
    fn frame_interest(&self, _: &()) -> bool {
        false
    }
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        t: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut f = Frame::new(renderer, bounds.size());
        let w = f.width();
        let h = f.height();
        let n = ((w / 5.0).floor() as usize).clamp(24, BARS);
        let dx = w / n as f32;
        let p = palette(t);
        let ink = if self.paused {
            p.text_muted
        } else if p.is_dark() {
            Color::from_rgb8(255, 101, 112)
        } else {
            red()
        };
        let skip = self.samples.len().saturating_sub(n);
        for i in 0..n {
            let x = dx * i as f32;
            let v = self.samples.get(skip + i);
            let high = v.map_or(2., |amp| (amp * (h - 3.)).max(3.));
            f.fill_rectangle(
                Point::new(x, h - high),
                Size::new((dx * 0.73).max(1.), high),
                if v.is_some() { ink } else { p.border_strong },
            );
        }
        vec![f.into_geometry()]
    }
}
fn voice<'a>(a: &'a Record) -> El<'a> {
    let phase = a.phase();
    if phase.busy() {
        return busy(phase);
    }
    let compact = a.window.height < 410.;
    let duration = display_time(a.snapshot.ms);
    let label = match phase {
        Phase::Recording => "Recording",
        Phase::Paused => "Paused · input still on",
        Phase::Saved => "Voice saved",
        _ => "Microphone off",
    };
    let title = text(duration)
        .size(if compact { 30. } else { 42. })
        .font(Font {
            weight: font::Weight::Semibold,
            ..Font::default()
        });
    let ext = a
        .snapshot
        .saved
        .as_ref()
        .and_then(|s| s.path.extension())
        .and_then(|s| s.to_str())
        .unwrap_or_else(|| a.prefs.ext(Mode::Voice));
    let label = text(format!("{label}  ·  {}", ext.to_uppercase()))
        .size(14.)
        .style(move |t| text::Style {
            color: Some(if phase == Phase::Recording {
                if palette(t).is_dark() {
                    Color::from_rgb8(255, 110, 120)
                } else {
                    red()
                }
            } else {
                palette(t).text_muted
            }),
        });
    let head = column![title, label].spacing(3).align_x(Alignment::Center);
    let intro: El<'_> = if phase == Phase::Off {
        container(
            column![
                enz_icon("audio-lines")
                    .size(if compact { 40. } else { 58. })
                    .into_element(),
                muted("Start a voice recording")
            ]
            .spacing(8)
            .align_x(Alignment::Center),
        )
        .center(Fill)
        .into()
    } else {
        canvas(Wave {
            samples: &a.snapshot.wave,
            paused: phase == Phase::Paused,
        })
        .width(Fill)
        .height(Fill)
        .into()
    };
    let actions = if phase.active() {
        transport(a)
    } else if phase == Phase::Saved {
        if a.recent.first().is_some_and(|take| a.speech.offers(take)) {
            column![
                saved(a),
                action(
                    "Transcribe locally",
                    "transcribe",
                    Msg::ShowTranscript(0),
                    Kind::Ghost
                )
            ]
            .align_x(Alignment::Center)
            .spacing(4)
            .into()
        } else {
            saved(a)
        }
    } else {
        round(
            a,
            "primary",
            "mic",
            "Start voice recording",
            Msg::Primary,
            true,
            true,
        )
    };
    let spaced = column![head, intro, actions]
        .width(Length::Fill.max(670.))
        .height(Fill)
        .align_x(Alignment::Center)
        .spacing(if compact { 8 } else { 20 })
        .padding([if compact { 2. } else { 14. }, 4.]);
    container(spaced).center(Fill).into()
}
fn settings_choice<'a>(label: &'static str, id: &'static str, msg: Msg, selected: bool) -> El<'a> {
    enz_button(label, msg)
        .id(Id::new(id))
        .size_tokens(ButtonSizeTokens {
            padding_x: 5.,
            ..ButtonSize::Lg.tokens()
        })
        .fill_width(true)
        .selected(selected)
        .kind(if selected {
            Kind::Accent
        } else {
            Kind::Primary
        })
        .into_element()
}
fn settings<'a>(a: &Record) -> El<'a> {
    let p = a.prefs;
    let opts = settings_choice;
    let mut devices = row![].spacing(6);
    for (i, id) in ["camera-0", "camera-1", "camera-2", "camera-3"]
        .into_iter()
        .enumerate()
    {
        devices = devices.push(opts(
            ["0", "1", "2", "3"][i],
            id,
            Msg::Camera(i as u8),
            p.camera == i as u8,
        ));
    }
    let toggle = |label: &str, id: &'static str, on: bool, msg: Msg| {
        row![
            heading(label, 15.),
            Space::new().width(Fill),
            enz_button(if on { "On" } else { "Off" }, msg)
                .id(Id::new(id))
                .aria_label(format!("{label}: {}", if on { "On" } else { "Off" }))
                .size(ButtonSize::Lg)
                .kind(if on { Kind::Accent } else { Kind::Primary })
                .selected(on)
                .into_element()
        ]
        .align_y(Alignment::Center)
    };
    let mut rows=column![
    heading("Photo format",15.),
    row![opts("JPEG","jpeg",Msg::Photo(Photo::Jpeg),p.photo==Photo::Jpeg),opts("PNG","png",Msg::Photo(Photo::Png),p.photo==Photo::Png)].spacing(6),
    heading("Video format",15.),
if sandboxed(){ muted("WebM · VP8") } else { row![opts("MP4 · H.264","mp4",Msg::Video(Video::Mp4),p.video==Video::Mp4),opts("WebM · VP8","webm",Msg::Video(Video::Webm),p.video==Video::Webm)].spacing(6).into() },
    heading("Voice format",15.),
    row![opts("WAV","wav",Msg::Audio(Audio::Wav),p.audio==Audio::Wav),opts("FLAC","flac",Msg::Audio(Audio::Flac),p.audio==Audio::Flac),opts("Opus","opus",Msg::Audio(Audio::Opus),p.audio==Audio::Opus)].spacing(6),
    toggle("Center-focus blur","blur",p.blur,Msg::Blur),
    muted("Softens the edges, not people. Keep your subject in the center. Preview and output use the same effect."),
    heading("Camera size",15.),
    row![opts("640 × 480","sd",Msg::Resolution(Resolution::Standard),p.resolution==Resolution::Standard),opts("1280 × 720","hd",Msg::Resolution(Resolution::Hd),p.resolution==Resolution::Hd)].spacing(6),
    muted("24 fps. Preview fills the window; the file keeps the whole selected frame. HD requires camera support."),
    heading("Camera · /dev/video",15.),devices,
    heading("Audio input",15.),
if sandboxed(){ muted("PulseAudio / PipeWire") } else { row![opts("Pulse / PipeWire","pulse",Msg::Device(Device::Pulse),p.device==Device::Pulse),opts("ALSA","alsa",Msg::Device(Device::Alsa),p.device==Device::Alsa)].spacing(6).into() },
    muted("Default input, mono at 48 kHz. Video starts silent unless you enable Mic in the preview."),
    toggle("Keep titlebar visible","motion",a.reduced,Msg::Reduce),
    muted("Photos, videos and voice takes go to the Record folder in Pictures, Videos and Music respectively."),
    muted("Pause stops writing. Inputs stay on until you stop or discard the take.")
 ].spacing(10).width(Fill);
    if let Some(note) = a.notice {
        rows = rows.push(muted(note))
    }
    rows.into()
}
fn sheet(a: &Record) -> El<'_> {
    if a.sheet == Sheet::Transcript {
        return transcript(a);
    }
    if a.sheet == Sheet::Confirm {
        let title = if a.quitting {
            "Before you quit"
        } else {
            "Discard this take?"
        };
        let body = column![
            heading(title, 23.),
            muted("Discarding removes this unsaved recording."),
            row![
                action("Keep", "keep", Msg::Keep, Kind::Primary),
                action("Save", "primary", Msg::Primary, Kind::Accent),
                action("Discard", "discard", Msg::Discard, Kind::Destructive)
            ]
            .spacing(7)
        ]
        .spacing(18)
        .align_x(Alignment::Center);
        return container(container(body).padding(12)).center(Fill).into();
    }
    let caption = match a.sheet {
        Sheet::Settings => "Settings",
        Sheet::Recent => "Recent takes",
        _ => "Keyboard shortcuts",
    };
    let header = row![
        heading(caption, 18.),
        Space::new().width(Fill),
        action("Done", "done", Msg::Back, Kind::Ghost)
    ]
    .align_y(Alignment::Center);
    let inner: El<'_> = match a.sheet {
        Sheet::Settings => settings(a),
        Sheet::Recent => {
            let mut list = column![muted("This session · select a take to open it")].spacing(12);
            if a.recent.is_empty() {
                list = list.push(heading("No takes yet", 19.))
            }
            for (i, t) in a.recent.iter().enumerate() {
                let title = t
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let sub = if t.mode == Mode::Photo {
                    "Photo".into()
                } else {
                    format!("{} · {}", t.mode.name(), display_time(t.duration))
                };
                list = list.push(
                    row![
                        column![heading(title, 14.), muted(sub)].width(Fill),
                        enz_button("Open", Msg::Open(i))
                            .aria_label(format!("Open take {}", i + 1))
                            .id(Id::from(format!("open-{i}")))
                            .size(ButtonSize::Lg)
                            .into_element()
                    ]
                    .align_y(Alignment::Center)
                    .spacing(9),
                );
                if a.mode == Mode::Voice && a.speech.offers(t) {
                    list = list.push(
                        enz_button("Transcribe locally", Msg::ShowTranscript(i))
                            .aria_label(format!("Transcribe voice take {} locally", i + 1))
                            .id(Id::from(format!("transcribe-{i}")))
                            .kind(Kind::Ghost)
                            .size(ButtonSize::Lg)
                            .into_element(),
                    )
                }
            }
            if let Some(note) = a.notice {
                list = list.push(muted(note))
            }
            list.into()
        }
        _ => {
            let mut list = column![].spacing(14);
            for (desc, key) in [
                ("Photo · Video · Voice", "Ctrl 1 · 2 · 3"),
                ("Main control", "Space"),
                ("Pause or resume", "P"),
                ("Center-focus blur", "B"),
                ("Settings", "Ctrl ,"),
                ("Recent takes", "Ctrl O"),
                ("Fullscreen", "F11"),
                ("Back or cancel", "Esc"),
                ("Quit", "Ctrl Q"),
            ] {
                list = list.push(
                    row![
                        text(desc).size(14),
                        Space::new().width(Fill),
                        heading(key, 14.)
                    ]
                    .align_y(Alignment::Center),
                )
            }
            list.push(muted("The red square stops and saves. Pause stops writes, not access to the inputs. Use Stop or Discard to release them.")).into()
        }
    };
    let panel = column![
        header,
        enz_scroll_view(container(inner).width(Fill))
            .insets(
                0.,
                enzui_theme::text_defaults::scrollbar()
                    .normalized()
                    .hit_width,
                0.,
                0.
            )
            .id(Id::new(match a.sheet {
                Sheet::Settings => "settings-body",
                Sheet::Recent => "recent-body",
                _ => "help-body",
            }))
            .into_element()
    ]
    .width(Length::Fill.max(520.))
    .height(Fill)
    .spacing(14);
    container(panel)
        .center_x(Fill)
        .height(Fill)
        .padding([12., 16.])
        .into()
}

fn transcript(a: &Record) -> El<'_> {
    use crate::speech::Page;
    let s = &a.speech;
    let Some(take) = a.recent.get(s.index) else {
        return action("Back", "done", Msg::Back, Kind::Primary);
    };
    let running = matches!(s.page, Page::Working(_));
    let header = row![
        heading("Transcript", 18.),
        Space::new().width(Fill),
        action(
            if running { "Cancel" } else { "Done" },
            "done",
            Msg::Back,
            Kind::Ghost
        )
    ]
    .align_y(Alignment::Center);
    let identity = take.path.file_name().unwrap_or_default().to_string_lossy();
    let take_line = column![
        heading(identity, 14.),
        muted(format!(
            "{}  ·  On this device",
            display_time(take.duration)
        ))
    ]
    .spacing(5);
    let body:El<'_>=match &s.page{
        Page::Ready(text_value)=>column![
            text(text_value.plain()).size(17.).wrapping(text::Wrapping::WordOrGlyph),
            muted("Check the wording before using it. Done clears this text.")
        ].spacing(15).into(),
        Page::Review=>column![
            heading("Transcribe locally",20.),
            text("Only this take goes to the local speech model. Nothing is uploaded or saved as text.").size(15.),
            muted("Closing this view clears the transcript.")
        ].spacing(10).into(),
        Page::Working(stage)=>column![
            heading(stage.label(),18.),
            muted("Cancel stops this request. Your recording stays saved.")
        ].spacing(9).into(),
        Page::Error(error)=>column![
            heading("No transcript",19.),
            text(error.label()).size(15.)
        ].spacing(9).into(),
    };
    let content = column![take_line, body]
        .spacing(18)
        .width(Fill)
        .padding([2, 4]);
    let scroll = enz_scroll_view(content)
        .insets(
            0.,
            enzui_theme::text_defaults::scrollbar()
                .normalized()
                .hit_width,
            0.,
            0.,
        )
        .id(Id::new("transcript-body"))
        .into_element();
    let mut panel = column![header, scroll]
        .spacing(10)
        .width(Length::Fill.max(520.))
        .height(Fill);
    let button = match &s.page {
        Page::Review => Some(action(
            "Transcribe",
            "transcribe-now",
            Msg::Transcribe,
            Kind::Accent,
        )),
        Page::Ready(_) => Some(action(
            match s.copied {
                None => "Copy text",
                Some(true) => "Copied",
                Some(false) => "Copy failed · retry",
            },
            "copy-text",
            Msg::CopyTranscript,
            Kind::Primary,
        )),
        Page::Error(e) if e.retry() => Some(action(
            "Try again",
            "transcribe-now",
            Msg::Transcribe,
            Kind::Accent,
        )),
        _ => None,
    };
    if let Some(button) = button {
        panel = panel.push(container(button).center_x(Fill))
    }
    container(panel)
        .padding([8, 16])
        .center_x(Fill)
        .height(Fill)
        .into()
}
