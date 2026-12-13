#![forbid(unsafe_code)]
mod app;
mod events;
mod focus;
mod model;
mod pipeline;
mod session;
mod speech;
mod take;
#[cfg(test)]
mod tests;
mod view;
const APP_ID: &str = "org.enzimos.Record";
fn main() -> iced::Result {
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
                println!("enz-record {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--check" => {
                if !pipeline::ffmpeg()
                    .arg("-version")
                    .status()
                    .is_ok_and(|s| s.success())
                {
                    eprintln!("FFmpeg is missing or unusable at /usr/bin/ffmpeg.");
                    std::process::exit(1)
                }
                println!(
                    "Record {} · FFmpeg available · no devices opened",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            "-h" | "--help" => {
                println!(
                    "Usage: enz-record [--photo | --video | --voice] [--light | --dark] [--reduce-motion] [--check | --version]"
                );
                return Ok(());
            }
            _ => {
                eprintln!("Unknown option. Use enz-record --help.");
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
        eprintln!(
            "Record needs a graphical session. Use enz-record --check for a headless self-check."
        );
        std::process::exit(1)
    }
    let id = DesktopApplicationIdentity::new(APP_ID).expect("valid Record identity");
    let window = id.apply_to_window_settings(iced::window::Settings {
        size: app::size(mode),
        min_size: Some(app::MIN),
        exit_on_close_request: false,
        ..id.window_settings(ShellLayout::TitlebarContent)
    });
    enzui_widgets::app_setup::run(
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
        .title("Record")
        .theme(app::Record::theme)
        .subscription(app::Record::subscription)
        .window(window),
    )
}
