use super::*;
use crate::{
    app,
    model::{Audio, Snapshot},
    take::Draft,
    tests::{cfg, click, fixture, send, visible},
};
use backend::Limits;
use iced::keyboard::{Key, key::Named};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};
const PHRASE: &str = "Meet me by the river at nine. Bring the map.";
fn tone() -> Vec<u8> {
    (0..24_000)
        .flat_map(|i| (((i % 128 - 64) * 90) as i16).to_le_bytes())
        .collect()
}
fn publish(dir: &Path, fmt: Audio, bytes: &[u8]) -> Take {
    let mut p = cfg(Mode::Voice);
    p.prefs.audio = fmt;
    let mut draft = Draft::new(dir, p).unwrap();
    draft.audio(bytes).unwrap();
    let t = draft.finish(None).unwrap();
    assert!(t.voice.is_some());
    t
}
fn saved(dark: bool, take: Take, bytes: &[u8]) -> Record {
    let mut app = fixture(dark, Mode::Voice);
    app.snapshot = Snapshot {
        phase: Phase::Saved,
        ms: take.duration,
        saved: Some(take.clone()),
        ..Default::default()
    };
    for chunk in bytes.chunks((bytes.len() / 144).max(2) & !1) {
        app.snapshot.signal(chunk)
    }
    app.recent.push(take);
    app
}
fn answer(app: &mut Record, msg: Reply) {
    let id = app.speech.generation;
    send(app, Msg::Speech(id, msg))
}
fn enable(app: &mut Record) {
    answer(
        app,
        Reply::Probed(Some(Limits {
            bytes: 1_920_000,
            seconds: 60,
            timeout_ms: 120_000,
        })),
    )
}
fn begin(app: &mut Record) {
    enable(app);
    click(app, "transcribe");
    assert_eq!(app.sheet, Sheet::Transcript);
    assert!(matches!(app.speech.page, Page::Review) && app.speech.cancel.is_none());
    click(app, "transcribe-now");
    assert!(matches!(app.speech.page, Page::Working(Stage::Preparing)));
}
#[tokio::test]
async fn saved_formats_are_decoded_and_normalized_not_renamed() {
    let d = tempfile::tempdir().unwrap();
    let pcm = tone();
    for f in [Audio::Wav, Audio::Flac, Audio::Opus] {
        let t = publish(d.path(), f, &pcm);
        let bytes = sound::pcm(t.clone()).await.unwrap();
        assert!(bytes.len().abs_diff(16_000) < 650);
        assert!(bytes.iter().any(|b| *b != 0));
        let _audio = enzui_ai::Audio::from_pcm_s16le(16_000, 1, &bytes).unwrap();
        let fd = enzui_ai::sealed_memfd("record-test", &bytes).unwrap();
        let seals = rustix::fs::fcntl_get_seals(&fd).unwrap();
        use rustix::fs::SealFlags as F;
        assert!(seals.contains(F::SHRINK | F::GROW | F::WRITE | F::SEAL));
        assert!(t.path.is_file());
    }
}
#[tokio::test]
async fn receipt_rejects_replacement_tampering_links_and_oversize() {
    let d = tempfile::tempdir().unwrap();
    let pcm = tone();
    let t = publish(d.path(), Audio::Wav, &pcm);
    let mut fake = t.clone();
    fake.mode = Mode::Video;
    assert_eq!(sound::pcm(fake).await.unwrap_err(), Problem::Changed);
    let mut fake = t.clone();
    fake.voice = None;
    assert_eq!(sound::pcm(fake).await.unwrap_err(), Problem::Changed);
    let link = d.path().join("link.wav");
    symlink(&t.path, &link).unwrap();
    let mut fake = t.clone();
    fake.path = link;
    assert_eq!(sound::pcm(fake).await.unwrap_err(), Problem::Changed);
    fs::hard_link(&t.path, d.path().join("extra.wav")).unwrap();
    assert_eq!(sound::pcm(t).await.unwrap_err(), Problem::Changed);
    let t = publish(d.path(), Audio::Flac, &pcm);
    let old = d.path().join("moved.flac");
    fs::rename(&t.path, &old).unwrap();
    fs::copy(&old, &t.path).unwrap();
    assert_eq!(sound::pcm(t).await.unwrap_err(), Problem::Changed);
    let t = publish(d.path(), Audio::Wav, &pcm);
    let mut same_size = fs::read(&t.path).unwrap();
    same_size[121] ^= 1;
    std::thread::sleep(std::time::Duration::from_millis(3));
    fs::write(&t.path, same_size).unwrap();
    assert_eq!(sound::pcm(t).await.unwrap_err(), Problem::Changed);
    let t = publish(d.path(), Audio::Wav, &pcm);
    let file = fs::File::open(&t.path).unwrap();
    assert!(Receipt::issue(&file, Audio::Wav, 60_001).is_none());
    fs::set_permissions(&t.path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(Receipt::issue(&file, Audio::Wav, 500).is_none());
    assert_eq!(sound::pcm(t).await.unwrap_err(), Problem::Changed);
}
#[test]
fn no_context_or_capability_means_no_action_or_extra_subscription() {
    let d = tempfile::tempdir().unwrap();
    let pcm = tone();
    let mut a = saved(false, publish(d.path(), Audio::Wav, &pcm), &pcm);
    let units = a.subscription().units();
    assert_eq!(a.probe_speech().units(), 0);
    send(&mut a, Msg::ShowTranscript(0));
    send(&mut a, Msg::Transcribe);
    assert!(a.speech.cancel.is_none() && a.sheet == Sheet::Main);
    visible(&a, &["open", "primary", "reveal"]);
    enable(&mut a);
    send(&mut a, Msg::ShowTranscript(9));
    assert_eq!(a.sheet, Sheet::Main);
    assert_eq!(a.subscription().units(), units);
    a.mode = Mode::Photo;
    send(&mut a, Msg::ShowTranscript(0));
    assert_eq!(a.sheet, Sheet::Main);
    a.mode = Mode::Voice;
    a.snapshot.phase = Phase::Recording;
    send(&mut a, Msg::ShowTranscript(0));
    assert_eq!(a.sheet, Sheet::Main);
}
#[test]
fn stale_results_cancellation_retry_and_recording_controls() {
    let d = tempfile::tempdir().unwrap();
    let pcm = tone();
    let mut a = saved(true, publish(d.path(), Audio::Wav, &pcm), &pcm);
    begin(&mut a);
    let old = a.speech.generation;
    answer(&mut a, Reply::Progress(Stage::Consent));
    send(&mut a, Msg::Transcribe);
    assert_eq!(a.speech.generation, old);
    send(&mut a, Msg::Key(Key::Named(Named::Escape), false));
    assert_eq!(a.sheet, Sheet::Main);
    assert!(a.speech.cancel.is_none());
    send(
        &mut a,
        Msg::Speech(old, Reply::Finished(Transcript::new("discard".into()))),
    );
    assert!(matches!(a.speech.page, Page::Review));
    begin(&mut a);
    answer(&mut a, Reply::Finished(Err(Problem::Offline)));
    assert!(matches!(a.speech.page, Page::Error(Problem::Offline)));
    click(&mut a, "transcribe-now");
    send(
        &mut a,
        Msg::Speech(old, Reply::Finished(Err(Problem::Denied))),
    );
    assert!(matches!(a.speech.page, Page::Working(_)));
    answer(&mut a, Reply::Finished(Transcript::new(PHRASE.into())));
    assert!(matches!(&a.speech.page,Page::Ready(s) if s.plain()==PHRASE));
    assert!(!format!("{:?}", a.speech.page).contains(PHRASE));
    click(&mut a, "done");
    visible(&a, &["open", "primary", "reveal"]);
    assert!(matches!(a.speech.page, Page::Review));
    click(&mut a, "primary");
    assert_eq!(a.phase(), Phase::Off);
    send(&mut a, Msg::Sheet(Sheet::Recent));
    enable(&mut a);
    click(&mut a, "transcribe-0");
    click(&mut a, "transcribe-now");
    click(&mut a, "done");
    assert_eq!(a.sheet, Sheet::Recent);
    assert_eq!(a.recent.len(), 1);
    assert!(a.recent[0].path.is_file());
}
#[test]
fn result_is_bounded_plain_text_and_not_a_command() {
    assert_eq!(
        Transcript::new(" \u{202e}\r ".into()).unwrap_err(),
        Problem::Quiet
    );
    assert_eq!(
        Transcript::new("a".repeat(32769)).unwrap_err(),
        Problem::Failed
    );
    let t = Transcript::new("<b>words</b>\nline 2\u{202e}".into()).unwrap();
    assert_eq!(t.plain(), "<b>words</b>\nline 2");
}
#[test]
fn narrow_controls_and_both_themes_remain_visible() {
    let dir = tempfile::tempdir().unwrap();
    let pcm = tone();
    for dark in [false, true] {
        let mut a = saved(dark, publish(dir.path(), Audio::Opus, &pcm), &pcm);
        a.window = app::MIN;
        enable(&mut a);
        visible(&a, &["open", "primary", "reveal", "transcribe"]);
        click(&mut a, "transcribe");
        visible(&a, &["done", "transcribe-now"]);
        click(&mut a, "transcribe-now");
        visible(&a, &["done"]);
        answer(&mut a, Reply::Finished(Err(Problem::UpdateRequired)));
        visible(&a, &["done", "transcribe-now"]);
        click(&mut a, "transcribe-now");
        answer(
            &mut a,
            Reply::Finished(Transcript::new("Very long phrase. ".repeat(400))),
        );
        visible(&a, &["done", "copy-text"]);
    }
}
#[tokio::test]
async fn leaving_before_start_skips_audio_and_leaving_during_work_drops_pending_request() {
    let (tx, rx) = oneshot::channel::<()>();
    drop(tx);
    let should_not_start = async { panic!("cancelled before audio preparation") };
    assert_eq!(until_cancelled::<()>(rx, should_not_start).await, None);

    let (tx, rx) = oneshot::channel::<()>();
    let (started, ready) = oneshot::channel();
    let (alive, mut ended) = oneshot::channel::<()>();
    let pending = async move {
        let _guard = alive;
        let _ = started.send(());
        std::future::pending::<u8>().await
    };
    let task = tokio::spawn(until_cancelled(rx, pending));
    ready.await.unwrap();
    assert!(matches!(
        ended.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    drop(tx);
    assert!(task.await.unwrap().is_none());
    assert!(ended.await.is_err());

    let (_held, rx) = oneshot::channel::<()>();
    assert_eq!(until_cancelled(rx, async { 11 }).await, Some(11));
}
