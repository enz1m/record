use enzui_core::localization::{self, CatalogBuilder, Localizer};

pub(crate) const LOCALES: [(&str, &str); 11] = [
    ("en-US", include_str!("../assets/locales/en-US.ftl")),
    ("ar", include_str!("../assets/locales/ar.ftl")),
    ("de", include_str!("../assets/locales/de.ftl")),
    ("es", include_str!("../assets/locales/es.ftl")),
    ("fr", include_str!("../assets/locales/fr.ftl")),
    ("hu", include_str!("../assets/locales/hu.ftl")),
    ("it", include_str!("../assets/locales/it.ftl")),
    ("nl", include_str!("../assets/locales/nl.ftl")),
    ("pl", include_str!("../assets/locales/pl.ftl")),
    ("pt-BR", include_str!("../assets/locales/pt-BR.ftl")),
    ("sv", include_str!("../assets/locales/sv.ftl")),
];

pub(crate) fn from_environment() -> Localizer {
    let mut catalog = CatalogBuilder::new();
    for (locale, source) in LOCALES {
        catalog
            .add_resource(locale, source)
            .expect("valid embedded Record catalog");
    }
    Localizer::new(
        catalog.build(),
        localization::preferred_locales(),
        localization::Locale::default(),
    )
}

pub(crate) fn tr(key: &'static str) -> String {
    localization::text(key)
}

pub(crate) fn tr_with(key: &'static str, arguments: &[(&str, &str)]) -> String {
    let mut values = localization::Arguments::new();
    for (name, value) in arguments {
        values.set(*name, *value);
    }
    localization::text_with(key, &values)
}

pub(crate) fn tr_count(key: &'static str, count: usize) -> String {
    let mut values = localization::Arguments::new();
    values.set("count", count);
    localization::text_with(key, &values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn message_ids(source: &str) -> BTreeSet<&str> {
        source
            .lines()
            .filter_map(|line| {
                let (id, _) = line.split_once(" = ")?;
                (!id.starts_with(' ') && !id.starts_with('#')).then_some(id)
            })
            .collect()
    }

    #[test]
    fn every_catalog_covers_english_and_resolves_parameters() {
        let english = message_ids(LOCALES[0].1);
        assert_eq!(english.len(), 143);
        for (locale, source) in LOCALES {
            let localizer = Localizer::new(
                {
                    let mut catalog = CatalogBuilder::new();
                    catalog
                        .add_resource(locale, source)
                        .expect("valid translation");
                    catalog.build()
                },
                vec![locale.parse().expect("locale")],
                localization::Locale::default(),
            );
            localizer.scope(|| {
                assert_eq!(message_ids(source), english, "{locale}");
                assert_eq!(
                    tr("record-copy-failed"),
                    localization::text("record-copy-failed")
                );
                assert!(!tr("record-settings").is_empty(), "{locale}");
                let opened = tr_count("record-open-take", 3);
                assert_ne!(opened, "record-open-take", "{locale}");
            });
        }
    }

    #[test]
    fn german_scope_resolves_interface_errors_and_speech() {
        let localizer = from_environment();
        localizer.select(vec!["de-DE".parse().expect("locale")]);
        localizer.scope(|| {
            assert_eq!(tr("record-settings"), "Einstellungen");
            assert_eq!(tr("record-transcribe-local"), "Lokal transkribieren");
            assert_eq!(tr("problem-camera-absent-title"), "Kamera nicht gefunden");
            assert_eq!(tr("speech-preparing"), "Audio wird vorbereitet…");
            assert_eq!(
                tr_count("record-open-take", 2),
                "Aufnahme \u{2068}2\u{2069} öffnen"
            );
            assert_eq!(tr("record-photo"), "Foto");
            assert_eq!(
                tr_with("record-on-device", &[("time", "00:00:05")]),
                "\u{2068}00:00:05\u{2069}  ·  Auf diesem Gerät"
            );
        });
    }
}
