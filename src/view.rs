//! The same view function serves the Wayland app and offscreen native tests.
use crate::{
    app::{Msg, Record, Sheet},
    i18n::{tr, tr_count, tr_with},
    model::*,
};
use enzui_core::placement::Side;

use enzui_widgets::{
    action_bar::{ActionItem, Collector, enz_action_bar},
    activity_pulse::enz_activity_pulse,
    app_shell::{ShellLayout, ShellTokens, enz_app_shell},
    button::{
        ButtonIconPosition, ButtonKind as Kind, ButtonSize, ButtonSizeTokens, ButtonTokens,
        enz_button,
    },
    center_clamp_row::center_clamp_row,
    combo_box::enz_combo_box,
    icon::enz_icon,
    menu_button::ICON_ONLY_TRIGGER_ICON,
    popover::enz_popover,
    preferences_row::enz_preferences_row,
    scroll_view::enz_scroll_view,
    text::{TextSize, enz_text},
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
/// A text size of this app at the desktop text size.
fn px(size: f32) -> f32 {
    enzui_theme::text_scale::effective().apply_px(size)
}
fn red() -> Color {
    Color::from_rgb8(211, 40, 58)
}
fn heading<'a>(s: impl Into<String>, size: f32) -> El<'a> {
    text(s.into())
        .size(px(size))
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
        .size(px(13.))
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
    label: impl Into<String>,
    msg: Msg,
    big: bool,
    accent: bool,
) -> El<'a> {
    let label = label.into();
    let overlay = a.overlay();
    let diameter = if big {
        if a.window.height < 390. { 52. } else { 60. }
    } else {
        px(42.)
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
        icon_size: if big { 25. } else { px(20.) },
        ..ButtonSize::Xl.tokens()
    };
    enz_button(label.clone(), msg)
        .kind(k)
        .icon(icon)
        .icon_position(ButtonIconPosition::Only)
        .tooltip(match icon {
            "camera-off" | "folder-open" => &label,
            _ => "",
        })
        .aria_label(label)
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
fn compact_tabs(a: &Record) -> bool {
    // Over the preview the switcher shares the bar with two backed buttons.
    let room = if a.overlay() { 520. } else { 420. };
    a.window.width < enzui_theme::text_scale::ui_px(room)
}
fn tabs<'a>(a: &Record) -> El<'a> {
    let entries = [
        ("photo", "record-photo", "camera"),
        ("video", "record-video", "video"),
        ("voice", "record-voice", "mic"),
    ];
    let pages = entries
        .iter()
        .map(|(id, key, icon)| SwitcherPage::new(*id, tr(key)).with_icon(*icon))
        .collect();
    let strip = enz_view_switcher(pages, a.mode.index(), Msg::Mode)
        .icons_only(compact_tabs(a))
        .size(TextFieldSize::Sm)
        .tab_id_prefix("record-mode")
        .aria_label(tr("record-recording-mode"));
    let strip = container(strip).padding(if a.overlay() { 4 } else { 0 });
    let content: El<'_> = if a.overlay() {
        surface(strip, 23.)
    } else {
        strip.into()
    };
    container(content)
        .id(Id::new("record-tabs"))
        .center_x(Fill)
        .into()
}
fn titlebar<'a>(a: &Record) -> El<'a> {
    let overlay = a.overlay();
    let control =
        enzui_widgets::toolbar_icon::TitlebarAffordanceTokens::default().effective_control_size();
    let reserve = enzui_widgets::window_controls::default_control_size() + 8.0;
    // Over the preview the switcher's ring and the menu button's backing are
    // both visible, so the switcher keeps clear of the menu button. The
    // centred band clears the wider side; at icon-only widths the floating
    // band, already `reserve` in from the window edge, would then be too
    // narrow, so both sides clear the menu and close buttons directly.
    let (leading, trailing) = match (overlay, compact_tabs(a)) {
        (false, _) => (reserve, reserve),
        (true, false) => (reserve, reserve + control + 8.0),
        (true, true) => {
            let side = (2.0 * control + 32.0 - 2.0 * reserve).max(0.0);
            (side, side)
        }
    };
    let bar = container(center_clamp_row(
        Space::new().width(Length::Fixed(leading)).into(),
        tabs(a),
        Space::new().width(Length::Fixed(trailing)).into(),
    ))
    .width(Length::Fixed(a.window.width + 2.0 * reserve))
    .padding(iced::Padding::ZERO.left(reserve))
    .height(Fill);
    let menu = enz_action_bar(titlebar_actions(a), Msg::Menu)
        .collector(Collector::Kebab {
            icon: ICON_ONLY_TRIGGER_ICON.to_owned(),
            tokens: None,
        })
        .max_inline_actions(0)
        .overflow_open(a.menu)
        .on_dismiss(Msg::Dismiss)
        .menu_id_prefix("record-menu")
        .overflow_trigger_id(Id::new("record-overflow"));
    // Over the live preview the menu button rests on the close button's fill,
    // or a bright picture hides it. The tree stays the same in every mode, so
    // focus and an open menu survive the preview starting or stopping.
    let menu = container(menu.into_element())
        .width(Length::Fixed(control))
        .style(move |t| container::Style {
            background: overlay.then(|| palette(t).surface_hover.into()),
            border: iced::border::rounded(control / 2.),
            ..Default::default()
        });
    let rtl = enzui_core::placement::resolve_direction(None)
        == enzui_core::placement::Direction::RightToLeft;
    let actions = enz_title_bar()
        // The band shares its residual with an empty title slot.
        .push(
            container(menu)
                .width(Length::FillPortion(u16::MAX))
                .align_x(if rtl {
                    Alignment::Start
                } else {
                    Alignment::End
                }),
        )
        .id("record-titlebar")
        .into_element();
    stack![bar, actions].width(Fill).height(Fill).into()
}
fn titlebar_actions<'a>(a: &Record) -> Vec<ActionItem<'a, Msg>> {
    let mut items = Vec::new();
    if a.phase().active() && a.sheet == Sheet::Main {
        items.push(ActionItem::icon(
            "record.pause",
            "pause",
            tr(if a.phase() == Phase::Paused {
                "record-resume"
            } else {
                "record-pause"
            }),
            Msg::Pause,
        ));
        items.push(ActionItem::icon(
            "record.finish",
            "square",
            tr("record-stop-save"),
            Msg::Primary,
        ));
        items.push(ActionItem::icon(
            "record.discard",
            "trash-2",
            tr("record-discard-take"),
            Msg::Cancel,
        ));
    } else if !a.phase().busy() && a.sheet == Sheet::Main {
        if a.phase() != Phase::Saved {
            items.push(ActionItem::icon(
                "record.settings",
                "settings",
                tr("record-settings"),
                Msg::Options,
            ));
        }
        items.push(ActionItem::icon(
            "record.recent",
            "folder-open",
            tr("record-recent-takes"),
            Msg::Sheet(Sheet::Recent),
        ));
        items.push(ActionItem::icon(
            "record.keys",
            "keyboard",
            tr("record-keyboard-shortcuts"),
            Msg::Sheet(Sheet::Help),
        ));
    }
    items.push(ActionItem::icon(
        "record.fullscreen",
        "maximize",
        tr(if a.fullscreen {
            "record-leave-fullscreen"
        } else {
            "record-fullscreen"
        }),
        Msg::Fullscreen,
    ));
    items.push(crate::about::INFO.action(Msg::AppAbout(
        enzui_widgets::about_dialog::AboutAction::Show,
    )));
    items
}
fn shell_tokens() -> ShellTokens {
    ShellTokens::default().gap(0.)
}
pub(crate) fn shell(a: &Record, scrim: bool) -> El<'_> {
    enz_app_shell(move || body(a))
        .tokens(shell_tokens())
        .layout(if a.overlay() {
            ShellLayout::FloatingTitlebar
        } else {
            ShellLayout::TitlebarContent
        })
        .titlebar_with_geometry(move |_| titlebar(a))
        .titlebar_scrim(scrim)
        .chrome_visible(a.shown())
        .fullscreen(a.fullscreen)
        .fullscreen_chrome_visible(true)
        .on_close(Msg::Close)
        .on_window_gesture(Msg::Window)
        .into_element()
}

pub fn root(a: &Record) -> El<'_> {
    crate::about::INFO.host(a.about_open, main_view(a), Msg::AppAbout)
}
fn main_view(a: &Record) -> El<'_> {
    let overlay = a.overlay();
    let shell = shell(a, false);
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
    if let Some(note) = &a.notice {
        rows = rows.push(container(muted(note)).center_x(Fill))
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
    let text = tr(if phase == Phase::Saving {
        "record-saving"
    } else {
        "record-connecting"
    });
    let mut center = column![heading(text, 18.)]
        .align_x(Alignment::Center)
        .spacing(16);
    if phase == Phase::Opening {
        center = center.push(action(
            tr("record-cancel"),
            "cancel",
            Msg::Cancel,
            Kind::Primary,
        ))
    }
    container(center).center(Fill).into()
}
fn failure<'a>(a: &'a Record, e: Problem) -> El<'a> {
    let icon = if a.mode.camera() {
        "camera-off"
    } else {
        "mic-off"
    };
    let title = match &a.prefs.microphone {
        Some(gone) if e == Problem::MicGone => {
            tr_with("problem-mic-gone-title", &[("name", &gone.name)])
        }
        _ => e.title(),
    };
    let mut center = column![
        enz_icon(icon).size(32.).into_element(),
        heading(title, 20.),
        text(e.hint())
            .size(px(13.))
            .width(Fill)
            .align_x(Alignment::Center)
            .style(|t| text::Style {
                color: Some(palette(t).text_muted),
            })
    ]
    .spacing(10)
    .align_x(Alignment::Center)
    .width(Length::Fill.max(324.));
    if a.snapshot.recovery.is_some() {
        center = center.push(action(
            tr("record-show-recovery"),
            "recover",
            Msg::Recovery,
            Kind::Primary,
        ))
    }
    center = center.push(with_options(
        a,
        row![
            if e == Problem::MicGone {
                action(
                    tr("record-use-system-default"),
                    "default-microphone",
                    Msg::UseDefaultMicrophone,
                    Kind::Primary,
                )
            } else {
                action(
                    tr("record-settings"),
                    "options",
                    Msg::Options,
                    Kind::Primary,
                )
            },
            action(
                tr("record-try-again"),
                "primary",
                Msg::Primary,
                Kind::Accent
            )
        ]
        .spacing(10),
    ));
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
fn camera_off(a: &Record) -> El<'_> {
    let (icon, hint) = if a.mode == Mode::Photo {
        ("camera", "record-photo-preview")
    } else {
        ("video", "record-video-preview")
    };
    let picture = enz_icon(icon)
        .size(if a.window.height > 400. { 46. } else { 34. })
        .tint_theme_accent()
        .into_element();
    // A take from an earlier start has no picture to show behind its buttons.
    if a.phase() == Phase::Saved {
        let content = column![
            picture,
            heading(tr_with("record-saved", &[("mode", &a.mode.name())]), 22.),
            muted(display_time(a.snapshot.ms)),
            saved(a)
        ]
        .spacing(12)
        .align_x(Alignment::Center);
        return surface(container(content).center(Fill), 19.);
    }
    let content = column![
        picture,
        heading(tr("record-camera-off"), 22.),
        muted(tr(hint)),
        with_options(
            a,
            row![
                // Keeps the main button in the middle.
                Space::new().width(px(42.)),
                action(
                    tr("record-turn-on-camera"),
                    "primary",
                    Msg::Primary,
                    Kind::Accent
                ),
                options_button(a)
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        )
    ]
    .spacing(12)
    .align_x(Alignment::Center);
    surface(container(content).center(Fill), 19.)
}
fn pill<'a>(s: impl Into<String>) -> El<'a> {
    container(
        text(s.into())
            .size(px(14.))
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
        let mark = tr(if paused {
            "record-paused"
        } else {
            "record-recording"
        });
        if a.snapshot.mic_lost {
            return pill(tr("record-mic-lost"));
        }
        let mic = tr(if a.mic && a.snapshot.no_sound {
            "record-mic-no-sound"
        } else if a.mic {
            "record-mic-on"
        } else {
            "record-silent"
        });
        let content = row![
            text("●").size(px(14.)).color(if paused {
                Color::from_rgb8(255, 196, 75)
            } else {
                Color::from_rgb8(255, 83, 92)
            }),
            text(tr_with(
                "record-status",
                &[
                    ("mark", &mark),
                    ("time", &display_time(a.snapshot.ms)),
                    ("mic", &mic),
                ],
            ))
            .size(px(14.))
            .font(Font::default().tabular())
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
        return pill(tr_with("record-saved", &[("mode", &a.mode.name())]));
    }
    if phase == Phase::Saving {
        return pill(tr("record-saving"));
    }
    if phase == Phase::Opening && !a.adjusting() {
        return pill(tr("record-connecting"));
    }
    if a.mode == Mode::Video {
        return enz_button(
            tr(if a.mic {
                "record-mic-on"
            } else {
                "record-mic-off"
            }),
            Msg::Mic,
        )
        .icon(if a.mic { "mic" } else { "mic-off" })
        .aria_label(tr(if a.mic {
            "record-turn-off-audio"
        } else {
            "record-include-mic"
        }))
        .id(Id::new("mic"))
        .size(ButtonSize::Lg)
        .kind(if a.mic { Kind::Accent } else { Kind::Primary })
        .into_element();
    }
    if a.prefs.blur {
        return pill(tr("record-center-focus"));
    }
    Space::new().height(0.).into()
}
fn camera(a: &Record) -> El<'_> {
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
    if phase == Phase::Preview || a.adjusting() {
        let photo = a.mode == Mode::Photo;
        let shutter = round(
            a,
            "primary",
            if photo { "camera" } else { "video" },
            tr(if photo {
                "record-take-photo"
            } else if a.mic {
                "record-record-video-mic"
            } else {
                "record-record-silent"
            }),
            Msg::Primary,
            true,
            !photo,
        );
        controls = controls.push(with_options(
            a,
            row![
                round(
                    a,
                    "cancel",
                    "camera-off",
                    tr("record-turn-off-camera"),
                    Msg::Cancel,
                    false,
                    false
                ),
                shutter,
                options_button(a)
            ]
            .spacing(23)
            .align_y(Alignment::Center),
        ));
    } else if phase.active() {
        controls = controls.push(transport(a))
    } else if phase == Phase::Saved {
        controls = controls.push(saved(a))
    } else if phase == Phase::Opening {
        controls = controls.push(action(
            tr("record-cancel"),
            "cancel",
            Msg::Cancel,
            Kind::Primary,
        ))
    }
    let mut top = column![status(a)].spacing(4).align_x(Alignment::Center);
    if let Some(note) = &a.notice {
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
            tr("record-discard-take"),
            Msg::Cancel,
            false,
            false
        ),
        round(
            a,
            "primary",
            "square",
            tr("record-stop-save"),
            Msg::Primary,
            true,
            true
        ),
        round(
            a,
            "pause",
            if paused { "play" } else { "pause" },
            tr(if paused {
                "record-resume"
            } else {
                "record-pause"
            }),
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
            tr("record-show-folder"),
            Msg::Reveal,
            false,
            false
        ),
        action(
            tr(if a.mode == Mode::Photo {
                "record-open-photo"
            } else {
                "record-play-take"
            }),
            "open",
            Msg::Open(0),
            Kind::Accent
        ),
        action(tr("record-new"), "primary", Msg::Primary, Kind::Primary)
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
    let label = tr(match phase {
        Phase::Recording => "record-recording",
        Phase::Paused if a.snapshot.mic_lost => "record-mic-lost",
        Phase::Paused => "record-paused-input",
        Phase::Saved => "record-voice-saved",
        _ => "record-microphone-off",
    });
    let title = text(duration)
        .size(px(if compact { 30. } else { 42. }))
        .font(Font {
            weight: font::Weight::Semibold,
            numeric: font::Numeric::Tabular,
            ..Font::default()
        });
    let no_sound = phase == Phase::Recording && a.snapshot.no_sound;
    let ext = a
        .snapshot
        .saved
        .as_ref()
        .and_then(|s| s.path.extension())
        .and_then(|s| s.to_str())
        .unwrap_or_else(|| a.prefs.ext(Mode::Voice));
    let label = text(if no_sound {
        tr("record-no-sound")
    } else {
        tr_with(
            "record-voice-label",
            &[("label", &label), ("format", &ext.to_uppercase())],
        )
    })
    .size(px(14.))
    .align_x(Alignment::Center)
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
                muted(tr("record-start-voice"))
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
                    tr("record-transcribe-local"),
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
        let selector_width = ((a.window.width - 120.) / 2.).clamp(72., 200.);
        with_options(
            a,
            center_clamp_row(
                container(options_button(a))
                    .width(Length::Fixed(selector_width))
                    .align_x(Alignment::End)
                    .into(),
                round(
                    a,
                    "primary",
                    "mic",
                    tr("record-start-voice-action"),
                    Msg::Primary,
                    true,
                    true,
                ),
                choice_list(
                    "record-audio-input",
                    "voice-microphone",
                    microphone_choices(a),
                    &a.prefs.microphone,
                    selector_width,
                    !phase.active() && !phase.busy(),
                    Msg::Microphone,
                ),
            )
            .width(Length::Fill.max(500.))
            .height(Length::Fixed(64.)),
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
/// The options of the current mode, centred over the buttons in `actions`.
/// The popover lies behind them, so a press on the main button still acts
/// while the options are open.
fn with_options<'a>(a: &'a Record, actions: impl Into<El<'a>>) -> El<'a> {
    let anchor = Space::new().width(Fill).height(Fill);
    let popover = enz_popover(anchor, a.options.then(|| options(a)), || Msg::CloseOptions)
        .side(Side::Top)
        .alignment(enzui_core::placement::Alignment::Center)
        .width(options_width(a))
        .padding(8.)
        .label(tr(options_title(a.mode)))
        .scope(Id::new(crate::app::OPTIONS))
        .into_element();
    stack![actions.into()].push_under(popover).into()
}
fn options_width(a: &Record) -> f32 {
    enzui_theme::text_scale::ui_px(372.).min(a.window.width - 24.)
}
fn options_button<'a>(a: &Record) -> El<'a> {
    round(
        a,
        "options",
        "settings",
        tr(options_title(a.mode)),
        Msg::Options,
        false,
        false,
    )
}
fn options_title(mode: Mode) -> &'static str {
    match mode {
        Mode::Photo => "record-photo-options",
        Mode::Video => "record-video-options",
        Mode::Voice => "record-voice-options",
    }
}
/// A row whose list picks one of `values`.
fn choice<'a, T: Clone + PartialEq + 'a>(
    a: &Record,
    (icon, label, id): (&'static str, &'static str, &'static str),
    values: Vec<(String, T)>,
    current: &T,
    msg: impl Fn(T) -> Msg + 'a,
) -> El<'a> {
    let width = (options_width(a) / 2.).floor();
    enz_preferences_row(tr(label))
        .icon(icon)
        .control(choice_list(label, id, values, current, width, true, msg))
        .accessory_width(width)
        .label_min_width(64.)
        .into_element()
}
fn choice_list<'a, T: Clone + PartialEq + 'a>(
    label: &'static str,
    id: &'static str,
    values: Vec<(String, T)>,
    current: &T,
    width: f32,
    enabled: bool,
    msg: impl Fn(T) -> Msg + 'a,
) -> El<'a> {
    let selected = values.iter().position(|(_, value)| value == current);
    let (names, values): (Vec<_>, Vec<_>) = values.into_iter().unzip();
    let name = selected.and_then(|i| names.get(i).cloned());
    enz_combo_box("", names, name, |_| Msg::Activity)
        .aria_label(tr(label))
        .enabled(enabled)
        .selected_index(selected)
        .on_select_index(move |i| values.get(i).cloned().map_or(Msg::Activity, &msg))
        .size(TextFieldSize::Sm)
        .width(Length::Fixed(width))
        .id_prefix(id)
        .into_element()
}
fn microphone_choices(a: &Record) -> Vec<(String, Option<Source>)> {
    let mut found = vec![(tr("record-system-default"), None)];
    let connected = a.microphones.as_deref().unwrap_or_default();
    if let Some(chosen) = a
        .prefs
        .microphone
        .as_ref()
        .filter(|m| !connected.contains(m))
    {
        let name = if a.microphones.is_some() {
            tr_with("record-not-connected", &[("name", &chosen.name)])
        } else {
            chosen.name.clone()
        };
        found.push((name, Some(chosen.clone())));
    }
    found.extend(connected.iter().map(|m| (m.name.clone(), Some(m.clone()))));
    found
}
fn options(a: &Record) -> El<'_> {
    let p = &a.prefs;
    let mut rows = column![
        container(
            enz_text(tr(options_title(a.mode)))
                .size(TextSize::Headline)
                .into_element()
        )
        .padding([6., 12.])
    ]
    .spacing(2)
    .width(Fill);
    if a.mode.camera() {
        rows = rows.push(cameras(a)).push(choice(
            a,
            ("scan", "record-camera-size", "size"),
            vec![
                ("640 × 480".into(), Resolution::Standard),
                ("1280 × 720".into(), Resolution::Hd),
            ],
            &p.resolution,
            Msg::Resolution,
        ));
    }
    if a.mode == Mode::Video {
        rows = rows.push(choice(
            a,
            ("mic", "record-audio-input", "microphone"),
            microphone_choices(a),
            &p.microphone,
            Msg::Microphone,
        ));
    }
    match a.mode {
        Mode::Photo => {
            rows = rows.push(choice(
                a,
                ("image", "record-photo-format", "photo-format"),
                vec![("JPEG".into(), Photo::Jpeg), ("PNG".into(), Photo::Png)],
                &p.photo,
                Msg::Photo,
            ))
        }
        // The sandbox has an encoder for one format only.
        Mode::Video if sandboxed() => {}
        Mode::Video => {
            rows = rows.push(choice(
                a,
                ("file-play", "record-video-format", "video-format"),
                vec![("MP4".into(), Video::Mp4), ("WebM".into(), Video::Webm)],
                &p.video,
                Msg::Video,
            ))
        }
        Mode::Voice => {
            rows = rows.push(choice(
                a,
                ("file-music", "record-voice-format", "voice-format"),
                vec![
                    ("WAV".into(), Audio::Wav),
                    ("FLAC".into(), Audio::Flac),
                    ("Opus".into(), Audio::Opus),
                ],
                &p.audio,
                Msg::Audio,
            ))
        }
    }
    if a.mode.camera() {
        rows = rows
            .push(
                enz_preferences_row(tr("record-blur-title"))
                    .icon("focus")
                    .switch(p.blur, |_| Msg::Blur)
                    .switch_hover(false)
                    .id(Id::new("blur"))
                    .into_element(),
            )
            .push(
                enz_preferences_row(tr("record-keep-titlebar"))
                    .icon("panel-top")
                    .switch(a.reduced, |_| Msg::Reduce)
                    .switch_hover(false)
                    .id(Id::new("motion"))
                    .into_element(),
            );
    }
    if let Some(note) = &a.notice {
        rows = rows.push(container(muted(note)).padding([6., 12.]))
    }
    container(
        enz_scroll_view(rows)
            .id(Id::new("options-body"))
            .into_element(),
    )
    .height(Length::Shrink.max((a.window.height - 130.).max(160.)))
    .into()
}
fn cameras(a: &Record) -> El<'_> {
    const ROW: (&str, &str, &str) = ("camera", "record-camera-device", "camera");
    // The desktop names the cameras once it has let Record use one.
    if a.cameras.is_empty() {
        return enz_preferences_row(tr(ROW.1))
            .icon(ROW.0)
            .subtitle(tr("record-camera-list-hint"))
            .subtitle_wrap(true)
            .into_element();
    }
    let chosen = a
        .prefs
        .camera
        .as_ref()
        .and_then(|chosen| a.cameras.iter().find(|c| c.id == chosen.id))
        .unwrap_or(&a.cameras[0]);
    let list = a.cameras.iter().map(|c| (c.name.clone(), c.clone()));
    choice(a, ROW, list.collect(), chosen, Msg::Camera)
}
fn sheet(a: &Record) -> El<'_> {
    if a.sheet == Sheet::Transcript {
        return transcript(a);
    }
    if a.sheet == Sheet::Confirm {
        let title = tr(if a.quitting {
            "record-before-quit"
        } else {
            "record-discard-title"
        });
        let body = column![
            heading(title, 23.),
            muted(tr("record-discard-hint")),
            row![
                action(tr("record-keep"), "keep", Msg::Keep, Kind::Primary),
                action(tr("record-save"), "primary", Msg::Primary, Kind::Accent),
                action(
                    tr("record-discard"),
                    "discard",
                    Msg::Discard,
                    Kind::Destructive
                )
            ]
            .spacing(7)
        ]
        .spacing(18)
        .align_x(Alignment::Center);
        return container(container(body).padding(12)).center(Fill).into();
    }
    let caption = tr(match a.sheet {
        Sheet::Recent => "record-recent-takes",
        _ => "record-keyboard-shortcuts",
    });
    let header = row![
        heading(caption, 18.),
        Space::new().width(Fill),
        action(tr("record-done"), "done", Msg::Back, Kind::Ghost)
    ]
    .align_y(Alignment::Center);
    let inner: El<'_> = match a.sheet {
        Sheet::Recent => {
            let mut list = column![
                muted(tr("record-session-hint")),
                muted(tr("record-media-folders"))
            ]
            .spacing(12);
            if a.recent.is_empty() {
                list = list.push(heading(tr("record-no-takes"), 19.))
            }
            for (i, t) in a.recent.iter().enumerate() {
                let title = t
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let sub = if t.mode == Mode::Photo {
                    tr("record-photo")
                } else {
                    tr_with(
                        "record-take-detail",
                        &[
                            ("mode", &t.mode.name()),
                            ("time", &display_time(t.duration)),
                        ],
                    )
                };
                list = list.push(
                    row![
                        column![heading(title, 14.), muted(sub)].width(Fill),
                        enz_button(tr("record-open"), Msg::Open(i))
                            .aria_label(tr_count("record-open-take", i + 1))
                            .id(Id::from(format!("open-{i}")))
                            .size(ButtonSize::Lg)
                            .into_element()
                    ]
                    .align_y(Alignment::Center)
                    .spacing(9),
                );
                if a.mode == Mode::Voice && a.speech.offers(t) {
                    list = list.push(
                        enz_button(tr("record-transcribe-local"), Msg::ShowTranscript(i))
                            .aria_label(tr_count("record-transcribe-take", i + 1))
                            .id(Id::from(format!("transcribe-{i}")))
                            .kind(Kind::Ghost)
                            .size(ButtonSize::Lg)
                            .into_element(),
                    )
                }
            }
            if let Some(note) = &a.notice {
                list = list.push(muted(note))
            }
            list.into()
        }
        _ => {
            let mut list = column![].spacing(14);
            for (desc, key) in [
                ("record-mode-shortcuts", "Ctrl 1 · 2 · 3"),
                ("record-main-control", "Space"),
                ("record-pause-resume", "P"),
                ("record-blur-title", "B"),
                ("record-settings", "Ctrl ,"),
                ("record-recent-takes", "Ctrl O"),
                ("record-fullscreen", "F11"),
                ("record-back-cancel", "Esc"),
                ("record-quit", "Ctrl Q"),
            ] {
                list = list.push(
                    row![
                        text(tr(desc)).size(px(14.)),
                        Space::new().width(Fill),
                        heading(key, 14.)
                    ]
                    .align_y(Alignment::Center),
                )
            }
            list.push(muted(tr("record-help-hint"))).into()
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
        return action(tr("record-back"), "done", Msg::Back, Kind::Primary);
    };
    let running = matches!(s.page, Page::Working(_));
    let header = row![
        heading(tr("record-transcript"), 18.),
        Space::new().width(Fill),
        action(
            tr(if running {
                "record-cancel"
            } else {
                "record-done"
            }),
            "done",
            Msg::Back,
            Kind::Ghost
        )
    ]
    .align_y(Alignment::Center);
    let identity = take.path.file_name().unwrap_or_default().to_string_lossy();
    let take_line = column![
        heading(identity, 14.),
        muted(tr_with(
            "record-on-device",
            &[("time", &display_time(take.duration))],
        ))
    ]
    .spacing(5);
    let body: El<'_> = match &s.page {
        Page::Ready(text_value) => column![
            text(text_value.plain())
                .size(px(17.))
                .wrapping(text::Wrapping::WordOrGlyph),
            muted(tr("record-check-transcript"))
        ]
        .spacing(15)
        .into(),
        Page::Review => column![
            heading(tr("record-transcribe-local"), 20.),
            text(tr("record-transcript-privacy")).size(px(15.)),
            muted(tr("record-transcript-clears"))
        ]
        .spacing(10)
        .into(),
        Page::Working(stage) => column![
            heading(stage.label(), 18.),
            muted(tr("record-transcript-cancel"))
        ]
        .spacing(9)
        .into(),
        Page::Error(error @ crate::speech::Problem::UpdateRequired) => {
            text(error.label()).size(px(17.)).into()
        }
        Page::Error(error) => column![
            heading(tr("record-no-transcript"), 19.),
            text(error.label()).size(px(15.))
        ]
        .spacing(9)
        .into(),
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
            tr("record-transcribe"),
            "transcribe-now",
            Msg::Transcribe,
            Kind::Accent,
        )),
        Page::Ready(_) => Some(action(
            match s.copied {
                None => tr("record-copy-text"),
                Some(true) => tr("record-copied"),
                Some(false) => tr("record-copy-failed"),
            },
            "copy-text",
            Msg::CopyTranscript,
            Kind::Primary,
        )),
        Page::Error(e) if e.retry() => Some(action(
            tr("record-try-again"),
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
