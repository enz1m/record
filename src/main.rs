#![forbid(unsafe_code)]
mod about;
mod app;
mod camera;
mod events;
mod focus;
mod i18n;
mod model;
mod pipeline;
mod session;
mod speech;
mod take;
#[cfg(test)]
mod tests;
mod view;
const APP_ID: &str = "dev.enzim.Record";
fn main() -> iced::Result {
    i18n::from_environment().scope(run)
}
fn run() -> iced::Result {
    use enzui_widgets::{
        app_shell::{DesktopApplicationIdentity, ShellLayout},
        single_instance::{InstanceStart, SingleInstance},
    };
    use model::Mode;
    let mut theme = None;
    let mut mode = Mode::Photo;
    let mut reduced = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--photo" => mode = Mode::Photo,
            "--video" => mode = Mode::Video,
            "--voice" => mode = Mode::Voice,
            "--light" => theme = Some(false),
            "--dark" => theme = Some(true),
            "--reduce-motion" => reduced = true,
            "--version" => {
                println!("enzim-record {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--check" => {
                if !pipeline::ffmpeg()
                    .arg("-version")
                    .status()
                    .is_ok_and(|s| s.success())
                {
                    eprintln!("{}", i18n::tr("cli-ffmpeg-missing"));
                    std::process::exit(1)
                }
                println!(
                    "{}",
                    i18n::tr_with("cli-check-ok", &[("version", env!("CARGO_PKG_VERSION"))])
                );
                return Ok(());
            }
            "-h" | "--help" => {
                println!("{}", i18n::tr("cli-usage"));
                return Ok(());
            }
            _ => {
                eprintln!("{}", i18n::tr("cli-unknown-option"));
                std::process::exit(2)
            }
        }
    }
    let owner = match SingleInstance::start(APP_ID) {
        InstanceStart::Forwarded => return Ok(()),
        InstanceStart::Owner(o, _) => std::sync::Mutex::new(Some(o)),
    };
    let has = |name: &str| std::env::var_os(name).is_some_and(|s| !s.is_empty());
    if !(has("WAYLAND_DISPLAY") || has("WAYLAND_SOCKET") || cfg!(feature = "x11") && has("DISPLAY"))
    {
        eprintln!("{}", i18n::tr("cli-graphical-session"));
        std::process::exit(1)
    }
    let id = DesktopApplicationIdentity::new(APP_ID).expect("valid Record identity");
    let window = id.apply_to_window_settings(iced::window::Settings {
        size: app::size(mode),
        min_size: Some(app::MIN),
        exit_on_close_request: false,
        ..id.window_settings(ShellLayout::TitlebarContent)
    });
    enzui_widgets::app_setup::run_with_services(
        iced::application(
            move || {
                let instance = owner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
                    .unwrap_or_else(SingleInstance::standalone);
                app::Record::new(instance, theme, reduced, mode)
            },
            app::Record::update,
            view::root,
        )
        .title(|_: &app::Record| i18n::tr("record-record"))
        .theme(app::Record::theme)
        .subscription(app::Record::subscription)
        .window(window),
        enzui_widgets::app_setup::AppServices::default().localizer(i18n::from_environment()),
    )
}
