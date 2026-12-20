use enzui_widgets::about_dialog::AppAbout;

pub(crate) const INFO: AppAbout = AppAbout {
    name: "Record",
    icon: include_bytes!("../assets/record.svg"),
    description: "Take photos and record video or audio.",
    version: env!("CARGO_PKG_VERSION"),
    license: env!("CARGO_PKG_LICENSE"),
    repository: env!("CARGO_PKG_REPOSITORY"),
};
