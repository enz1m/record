use crate::{
    model::*,
    pipeline::Input,
    session::{Control, Session},
    take::Draft,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
fn scene(dir: &Path) -> PathBuf {
    let path = dir.join("synthetic-source.png");
    let tree = resvg::usvg::Tree::from_data(
        include_bytes!("../assets/studio-test.svg"),
        &Default::default(),
    )
    .unwrap();
    let mut pixels = resvg::tiny_skia::Pixmap::new(W, H).unwrap();
    resvg::render(&tree, Default::default(), &mut pixels.as_mut());
    image::save_buffer(&path, pixels.data(), W, H, image::ColorType::Rgba8).unwrap();
    path
}
pub(crate) fn cfg(mode: Mode) -> Plan {
    Plan {
        mode,
        prefs: Prefs::default(),
        video_mic: false,
    }
}
fn wait(s: &Session, test: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let until = Instant::now() + Duration::from_secs(18);
    loop {
        let state = s.snapshot();
        if test(&state) {
            return state;
        }
        assert!(
            state.phase != Phase::Error && Instant::now() < until,
            "{:?} {:?} {}ms",
            state.phase,
            state.problem,
            state.ms
        );
        thread::sleep(Duration::from_millis(15));
    }
}
fn run(plan: Plan, dir: &Path, fixture: &Path, ms: u64) -> Snapshot {
    let session = Session::start(
        plan.clone(),
        Input::Scene(fixture.into()),
        dir.join("private"),
    )
    .unwrap();
    if plan.mode.camera() {
        wait(&session, |s| s.phase == Phase::Preview);
        assert!(session.send(Control::Shutter {
            microphone: plan.video_mic,
            prefs: Box::new(plan.prefs.clone()),
        }))
    }
    if plan.mode != Mode::Photo {
        wait(&session, |s| s.phase == Phase::Recording && s.ms >= ms / 2);
        assert!(session.send(Control::Pause));
        let p = wait(&session, |s| s.phase == Phase::Paused);
        thread::sleep(Duration::from_millis(220));
        assert_eq!(session.snapshot().ms, p.ms);
        assert!(session.send(Control::Resume));
        wait(&session, |s| s.ms >= ms);
        assert!(session.send(Control::Save))
    }
    wait(&session, |s| s.phase == Phase::Saved)
}
fn inspect(shot: &Snapshot, expected: &[&str], name: &str) {
    inspect_size(shot, expected, name, Resolution::Standard)
}
fn inspect_size(shot: &Snapshot, expected: &[&str], name: &str, res: Resolution) {
    use std::os::unix::fs::PermissionsExt;
    let t = shot.saved.as_ref().unwrap();
    let p = &t.path;
    assert!(p.is_file());
    assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let result = Command::new("/usr/bin/ffprobe")
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-show_entries",
            "stream=codec_name,width,height,sample_rate,channels:format=duration",
            "-of",
            "json",
        ])
        .arg(p)
        .output()
        .unwrap();
    assert!(result.status.success());
    let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let streams = json["streams"].as_array().unwrap();
    let codecs = streams
        .iter()
        .map(|v| v["codec_name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(codecs, expected, "{name}");
    for stream in streams {
        if stream.get("width").is_some() {
            let (w, h) = res.dims();
            assert_eq!(stream["width"], w);
            assert_eq!(stream["height"], h);
        } else {
            assert_eq!(stream["channels"], 1);
            assert_eq!(stream["sample_rate"], "48000");
        }
    }
    if t.mode != Mode::Photo {
        let length: f64 = json["format"]["duration"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!(
            (length * 1000. - t.duration as f64).abs() <= 140.,
            "duration {length} expected {}",
            t.duration
        );
    }
    let ok = Command::new("/usr/bin/ffmpeg")
        .args([
            "-v",
            "error",
            "-xerror",
            "-nostdin",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(p)
        .args(["-map", "0", "-f", "null", "-"])
        .status()
        .unwrap();
    assert!(ok.success());
}
fn energy(im: &image::RgbImage, range: std::ops::Range<u32>) -> u64 {
    let mut e = 0;
    for y in 40..420 {
        for x in range.clone() {
            for k in 0..3 {
                e += im.get_pixel(x, y)[k].abs_diff(im.get_pixel(x + 1, y)[k]) as u64;
            }
        }
    }
    e
}
#[test]
fn audio_formats_capture_pause_save_and_decode() {
    let d = tempfile::tempdir().unwrap();
    let p = scene(d.path());
    for (format, name, codec) in [
        (Audio::Wav, "voice.wav", "pcm_s16le"),
        (Audio::Flac, "voice.flac", "flac"),
        (Audio::Opus, "voice.opus", "opus"),
    ] {
        let mut plan = cfg(Mode::Voice);
        plan.prefs.audio = format;
        let s = run(plan, d.path(), &p, 700);
        assert!(s.wave.len() >= 12 && s.wave.iter().any(|x| *x > 0.));
        inspect(&s, &[codec], name);
    }
}
#[test]
fn video_tracks_pause_mux_and_full_decode() {
    let d = tempfile::tempdir().unwrap();
    let p = scene(d.path());
    for (format, name, mic, expected) in [
        (Video::Mp4, "silent.mp4", false, vec!["h264"]),
        (Video::Mp4, "video.mp4", true, vec!["h264", "aac"]),
        (Video::Webm, "video.webm", true, vec!["vp8", "opus"]),
    ] {
        let mut plan = cfg(Mode::Video);
        plan.prefs.video = format;
        plan.video_mic = mic;
        plan.prefs.blur = mic;
        let s = run(plan, d.path(), &p, 1100);
        assert_eq!(s.wave.is_empty(), !mic);
        inspect(&s, &expected, name);
        let bytes = Command::new("/usr/bin/ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(&s.saved.as_ref().unwrap().path)
            .args([
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(bytes.status.success());
        let img = image::RgbImage::from_raw(W, H, bytes.stdout).unwrap();
        let reference = image::open(&p).unwrap().into_rgb8();
        let factor = energy(&img, 10..106) as f64 / energy(&reference, 10..106) as f64;
        if mic {
            assert!(factor < 0.49)
        } else {
            assert!(factor > 0.65)
        }
    }
}
#[test]
fn abort_removes_all_temporary_media() {
    let d = tempfile::tempdir().unwrap();
    let p = scene(d.path());
    let store = d.path().join("private");
    for m in [Mode::Video, Mode::Voice] {
        let s = Session::start(cfg(m), Input::Scene(p.clone()), store.clone()).unwrap();
        if m.camera() {
            wait(&s, |v| v.phase == Phase::Preview);
            s.send(Control::Shutter {
                microphone: false,
                prefs: Box::default(),
            });
        }
        wait(&s, |v| v.phase == Phase::Recording && v.ms >= 100);
        s.cancel();
        wait(&s, |v| v.phase == Phase::Off);
        drop(s);
        assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
    }
}
#[test]
fn input_loss_saves_what_was_recorded() {
    let d = tempfile::tempdir().unwrap();
    let p = scene(d.path());
    let s = Session::start(cfg(Mode::Voice), Input::Lost(p), d.path().join("private")).unwrap();
    let end = wait(&s, |v| v.phase == Phase::Saved);
    assert_eq!(end.stopped, Some(Problem::Disconnected));
    assert!(end.ms >= 500 && end.recovery.is_none());
    inspect(&end, &["pcm_s16le"], "voice-after-loss.wav");
}
#[test]
fn closing_without_an_answer_keeps_the_recording_for_the_next_start() {
    let d = tempfile::tempdir().unwrap();
    let store = d.path().join("private");
    let staged = || {
        fs::read_dir(&store)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.is_dir())
    };
    for (mode, codecs, sealable) in [
        (Mode::Voice, &["pcm_s16le"][..], true),
        (Mode::Video, &["h264", "opus"], true),
        (Mode::Video, &["h264", "opus"], false),
    ] {
        let mut plan = cfg(mode);
        plan.video_mic = mode == Mode::Video;
        let s = Session::start(plan, Input::Scene(scene(d.path())), store.clone()).unwrap();
        if mode == Mode::Video {
            wait(&s, |v| v.phase == Phase::Preview);
            s.send(Control::Shutter {
                microphone: true,
                prefs: Box::default(),
            });
        }
        wait(&s, |v| v.phase == Phase::Recording && v.ms >= 600);
        assert!(crate::take::save_staged(&staged().unwrap(), mode).is_none());
        drop(s);
        if !sealable {
            use std::os::unix::fs::PermissionsExt;
            let sound = staged().unwrap().join("audio.wav");
            fs::set_permissions(sound, fs::Permissions::from_mode(0o400)).unwrap();
        }
        let take = crate::take::save_staged(&staged().unwrap(), mode).unwrap();
        assert!(take.duration >= 500 && staged().is_none());
        let shot = Snapshot {
            saved: Some(take),
            ..Snapshot::default()
        };
        inspect(&shot, codecs, "left-behind");
    }
}
#[test]
fn a_stream_moved_to_the_computers_own_sound_has_lost_its_microphone() {
    let outputs = r#"[{"source":7,"properties":{"media.name":"12"}},
        {"source":9,"properties":{"media.name":"40"}}]"#;
    let sources = "7\tspeakers.monitor\tPipeWire\n9\tdesk\tPipeWire\n";
    let records =
        |stream, chosen| crate::pipeline::records_microphone(outputs, sources, stream, chosen);
    assert_eq!(records("12", None), Some(false));
    assert_eq!(records("40", None), Some(true));
    assert_eq!(records("99", None), None);
    assert_eq!(
        crate::pipeline::records_microphone(outputs, "", "40", None),
        None
    );
    assert_eq!(records("40", Some("headset")), Some(false));
    assert_eq!(records("40", Some("desk")), Some(true));
}
#[test]
fn refuse_existing_output_and_folder_redirects() {
    let d = tempfile::tempdir().unwrap();
    let target = d.path().join("take");
    let src = d.path().join("new");
    fs::write(&target, b"keep").unwrap();
    fs::write(&src, b"new").unwrap();
    assert!(crate::take::publish(&src, &target).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"keep");
    let link = d.path().join("redirect");
    std::os::unix::fs::symlink(d.path(), &link).unwrap();
    assert!(Draft::new(&link, cfg(Mode::Voice)).is_err());
}

use crate::{
    app::{Msg, Record, Sheet},
    view,
};
use iced::advanced::widget::Id;
pub(crate) fn fixture(dark: bool, m: Mode) -> Record {
    Record::new(
        enzui_widgets::single_instance::SingleInstance::standalone(),
        Some(dark),
        false,
        m,
    )
    .0
}
pub(crate) fn send(a: &mut Record, m: Msg) {
    let _ = a.update(m);
}
pub(crate) fn click(a: &mut Record, id: &str) {
    let mut sim = iced_test::Simulator::with_size(Default::default(), a.window, view::root(a));
    sim.draw(&a.theme());
    sim.click(Id::from(id.to_string()))
        .unwrap_or_else(|e| panic!("{id} {e:?}"));
    let msgs: Vec<_> = sim.into_messages().collect();
    assert!(!msgs.is_empty(), "no event {id}");
    for m in msgs {
        send(a, m)
    }
}
fn wait_view(a: &mut Record, goal: impl Fn(&Record) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        send(a, Msg::Tick);
        if goal(a) {
            return;
        }
        assert!(
            Instant::now() < deadline && a.phase() != Phase::Error,
            "{:?} {:?} {:?} {}ms",
            a.mode,
            a.phase(),
            a.snapshot.problem,
            a.snapshot.ms
        );
        thread::sleep(Duration::from_millis(20))
    }
}
pub(crate) fn visible(a: &Record, ids: &[&str]) {
    let mut ui = iced_test::Simulator::with_size(Default::default(), a.window, view::root(a));
    ui.draw(&a.theme());
    for id in ids {
        let target = ui
            .find(Id::from(id.to_string()))
            .unwrap_or_else(|e| panic!("{id} {e:?}"));
        let v = target
            .visible_bounds()
            .unwrap_or_else(|| panic!("{} {:?} {:?}", id, a.window, target));
        let b = target.bounds();
        assert!(
            v.width >= b.width - 1.
                && v.height >= b.height - 1.
                && v.height > 4.
                && v.width > 4.
                && v.x + v.width <= a.window.width + 1.
                && v.y + v.height <= a.window.height + 1.,
            "{id} clipped {:?} {:?} {:?}",
            a.mode,
            a.window,
            target
        );
    }
}
#[test]
fn no_hardware_on_boot_or_mode_change_and_safe_failure() {
    let mut a = fixture(false, Mode::Photo);
    assert_eq!(a.phase(), Phase::Off);
    click(&mut a, "record-mode-video");
    assert!(!a.mic);
    assert_eq!(a.phase(), Phase::Off);
    click(&mut a, "record-mode-voice");
    assert_eq!(a.phase(), Phase::Off);
    click(&mut a, "primary");
    wait_view(&mut a, |a| a.phase() == Phase::Error);
    assert_eq!(a.snapshot.problem, Some(Problem::MicAbsent));
    assert!(a.snapshot.saved.is_none());
}
#[test]
fn prefs_roundtrip_without_device_activation() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("settings.json");
    let mut a = fixture(false, Mode::Video);
    send(&mut a, Msg::Options);
    click(&mut a, "blur");
    for msg in [
        Msg::Photo(Photo::Png),
        Msg::Audio(Audio::Flac),
        Msg::Video(Video::Webm),
    ] {
        send(&mut a, msg);
    }
    assert!(a.options);
    assert_eq!(a.prefs.photo, Photo::Png);
    assert_eq!(a.prefs.audio, Audio::Flac);
    assert_eq!(a.prefs.video, Video::Webm);
    assert!(a.prefs.blur);
    assert!(!a.mic);
    assert_eq!(a.phase(), Phase::Off);
    a.prefs.save(&p).unwrap();
    assert_eq!(Prefs::read(&p), Some(a.prefs.clone()));
    for bytes in [
        br#"{"camera":9}"#.as_slice(),
        br#"{"input":"https://example.invalid/video"}"#.as_slice(),
        br#"{"shell":"no"}"#.as_slice(),
        br#"{"video_mic":true}"#.as_slice(),
    ] {
        fs::write(&p, bytes).unwrap();
        assert!(Prefs::read(&p).is_none());
    }
    fs::write(&p, format!("{{}}{}", " ".repeat(4096))).unwrap();
    assert!(Prefs::read(&p).is_none());
    a.prefs.save(&p).unwrap();
    let link = d.path().join("pointer.json");
    std::os::unix::fs::symlink(&p, &link).unwrap();
    assert!(Prefs::read(&link).is_none());
}
#[test]
fn pause_confirm_and_destroy_never_publish() {
    let d = tempfile::tempdir().unwrap();
    let mut a = fixture(true, Mode::Voice);
    a.substitute = Some((Input::Scene(scene(d.path())), d.path().join("private")));
    click(&mut a, "primary");
    wait_view(&mut a, |a| a.phase() == Phase::Recording);
    send(&mut a, Msg::Mode(1));
    assert_eq!(a.mode, Mode::Voice);
    // The close request may arrive before a queued pause is acknowledged.
    send(&mut a, Msg::Pause);
    send(&mut a, Msg::Close);
    assert_eq!(a.sheet, Sheet::Confirm);
    wait_view(&mut a, |a| a.phase() == Phase::Paused);
    let elapsed = a.snapshot.ms;
    thread::sleep(Duration::from_millis(225));
    send(&mut a, Msg::Tick);
    assert_eq!(
        a.phase(),
        Phase::Paused,
        "recording continued behind confirmation"
    );
    assert_eq!(a.snapshot.ms, elapsed);
    click(&mut a, "keep");
    assert!(!a.quitting);
    assert_eq!(a.phase(), Phase::Paused);
    send(&mut a, Msg::Pause);
    send(&mut a, Msg::Cancel);
    thread::sleep(Duration::from_millis(200));
    send(&mut a, Msg::Tick);
    assert_eq!(
        a.phase(),
        Phase::Paused,
        "queued resume escaped confirmation"
    );
    click(&mut a, "keep");
    click(&mut a, "pause");
    wait_view(&mut a, |a| a.phase() == Phase::Recording);
    click(&mut a, "cancel");
    wait_view(&mut a, |a| a.phase() == Phase::Paused);
    click(&mut a, "discard");
    assert_eq!(a.phase(), Phase::Off);
    assert!(a.recent.is_empty());
    assert_eq!(fs::read_dir(d.path().join("private")).unwrap().count(), 0);
}

#[test]
fn video_microphone_opt_in_does_not_survive_stop_or_mode_changes() {
    let mut a = fixture(false, Mode::Video);
    a.snapshot.phase = Phase::Preview;
    send(&mut a, Msg::Mic);
    assert!(a.mic);
    send(&mut a, Msg::Cancel);
    assert!(!a.mic);
    a.snapshot.phase = Phase::Preview;
    send(&mut a, Msg::Mic);
    assert!(a.mic);
    send(&mut a, Msg::Mode(2));
    assert!(!a.mic);
    assert_eq!(a.mode, Mode::Voice);
    send(&mut a, Msg::Mic);
    assert!(!a.mic);
}

#[test]
fn hidden_camera_preview_expires_after_idle() {
    let d = tempfile::tempdir().unwrap();
    let mut a = fixture(false, Mode::Photo);
    a.substitute = Some((Input::Scene(scene(d.path())), d.path().join("media")));
    send(&mut a, Msg::Primary);
    wait_view(&mut a, |a| a.phase() == Phase::Preview);
    send(&mut a, Msg::Mode(2));
    let idle = a.camera_idle;
    send(&mut a, Msg::CameraIdle(idle));
    assert!(a.session.is_none());
    assert_eq!(a.mode, Mode::Voice);
}

#[test]
fn camera_expiry_cannot_stop_a_new_voice_take() {
    let d = tempfile::tempdir().unwrap();
    let mut a = fixture(false, Mode::Photo);
    a.substitute = Some((Input::Lost(scene(d.path())), d.path().join("media")));
    send(&mut a, Msg::Primary);
    wait_view(&mut a, |a| a.phase() == Phase::Preview);
    send(&mut a, Msg::Mode(2));
    let idle = a.camera_idle;
    wait_view(&mut a, |a| a.phase() == Phase::Error);
    assert_eq!(a.camera_idle, 0);
    send(&mut a, Msg::Primary);
    wait_view(&mut a, |a| a.phase() == Phase::Recording);
    let session = a.session.as_ref().unwrap().events().id();
    send(&mut a, Msg::CameraIdle(idle));
    assert_eq!(a.session.as_ref().unwrap().events().id(), session);
    assert_eq!(a.phase(), Phase::Recording);
}

#[test]
fn a_recording_needs_the_microphone_it_was_set_to() {
    use crate::pipeline::require_microphone as require;
    let desk = Source {
        id: "usb-1".into(),
        name: "Desk Mic".into(),
    };
    let other = [Source {
        id: "usb-2".into(),
        name: "Headset".into(),
    }];
    assert_eq!(require(None, &[]), Err(Problem::MicMissing));
    assert_eq!(require(Some(&desk), &other), Err(Problem::MicGone));
    assert_eq!(require(None, &other), Ok(()));
}

#[test]
fn hidden_camera_never_records_instead_of_voice() {
    let d = tempfile::tempdir().unwrap();
    let mut a = fixture(false, Mode::Photo);
    a.substitute = Some((Input::Scene(scene(d.path())), d.path().join("media")));
    send(&mut a, Msg::Primary);
    wait_view(&mut a, |a| a.phase() == Phase::Preview);
    send(&mut a, Msg::Mode(2));
    assert_eq!(a.session_mode, Some(Mode::Photo));
    send(&mut a, Msg::Primary);
    assert_eq!(a.session_mode, Some(Mode::Voice));
    wait_view(&mut a, |a| a.phase() == Phase::Recording);
    assert_eq!(a.session_mode, Some(Mode::Voice));
    click(&mut a, "primary");
    wait_view(&mut a, |a| a.phase() == Phase::Saved);
    assert_eq!(a.snapshot.saved.as_ref().map(|t| t.mode), Some(Mode::Voice));
    inspect(&a.snapshot, &["pcm_s16le"], "voice-after-camera.wav");
}

#[test]
fn video_device_loss_saves_what_was_recorded() {
    let d = tempfile::tempdir().unwrap();
    let p = scene(d.path());
    let s = Session::start(cfg(Mode::Video), Input::Lost(p), d.path().join("private")).unwrap();
    wait(&s, |v| v.phase == Phase::Preview);
    s.send(Control::Shutter {
        microphone: false,
        prefs: Box::default(),
    });
    let end = wait(&s, |v| v.phase == Phase::Saved);
    assert_eq!(end.stopped, Some(Problem::Disconnected));
    inspect(&end, &["h264"], "video-after-loss.mp4");
}
#[test]
fn cancellation_during_photo_preview_never_creates_output_folder() {
    let d = tempfile::tempdir().unwrap();
    let p = scene(d.path());
    let store = d.path().join("not-created");
    let s = Session::start(cfg(Mode::Photo), Input::Scene(p), store.clone()).unwrap();
    wait(&s, |v| v.phase == Phase::Preview);
    s.cancel();
    wait(&s, |v| v.phase == Phase::Off);
    drop(s);
    assert!(!store.exists());
}

#[test]
fn microphone_choice_at_shutter_changes_the_actual_file() {
    let tmp = tempfile::tempdir().unwrap();
    let p = scene(tmp.path());
    for on in [true, false] {
        let mut a = fixture(false, Mode::Video);
        a.substitute = Some((Input::Scene(p.clone()), tmp.path().join("media")));
        click(&mut a, "primary");
        wait_view(&mut a, |a| a.phase() == Phase::Preview);
        click(&mut a, "mic");
        if !on {
            click(&mut a, "mic")
        }
        assert_eq!(a.mic, on);
        click(&mut a, "primary");
        assert_eq!(a.phase(), Phase::Opening);
        send(&mut a, Msg::Mic);
        assert_eq!(a.mic, on);
        wait_view(&mut a, |a| {
            a.phase() == Phase::Recording && a.snapshot.ms >= 850
        });
        assert_eq!(a.mic, on);
        click(&mut a, "primary");
        assert_eq!(a.phase(), Phase::Saving);
        send(&mut a, Msg::Cancel);
        assert_eq!(a.sheet, Sheet::Main);
        if on {
            send(&mut a, Msg::Close);
            assert!(a.quitting);
        }
        wait_view(&mut a, |a| a.phase() == Phase::Saved);
        assert!(!a.mic);
        if on {
            inspect(&a.snapshot, &["h264", "aac"], "ui-mic-on.mp4")
        } else {
            inspect(&a.snapshot, &["h264"], "ui-mic-off.mp4")
        }
    }
}

#[test]
fn blur_transition_protects_still_before_next_frame() {
    let d = tempfile::tempdir().unwrap();
    let mut a = fixture(false, Mode::Photo);
    a.substitute = Some((Input::Scene(scene(d.path())), d.path().join("media")));
    send(&mut a, Msg::Primary);
    wait_view(&mut a, |a| a.phase() == Phase::Preview);
    for on in [true, false] {
        send(&mut a, Msg::Blur);
        assert_eq!(a.phase(), Phase::Opening);
        send(&mut a, Msg::Primary);
        wait_view(&mut a, |a| a.phase() == Phase::Preview);
        assert_eq!(a.snapshot.blurred, on);
    }
    send(&mut a, Msg::Cancel);
    assert_eq!(a.phase(), Phase::Off);
}
#[test]
fn the_last_picture_stays_until_the_sound_ends() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = cfg(Mode::Video);
    plan.video_mic = true;
    let pixels = bytes::Bytes::from(vec![0; plan.prefs.resolution.bytes()]);
    let mut draft = Draft::new(dir.path(), plan).unwrap();
    draft.frame(&pixels, || false).unwrap();
    draft.audio(&vec![1; SAMPLE_RATE as usize * 2]).unwrap();
    let saved = draft.finish(None).unwrap();
    assert_eq!(saved.duration, 1000);
    assert!(saved.problem.is_none());
    let output = Command::new("/usr/bin/ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(saved.path)
        .args(["-map", "0:a", "-f", "s16le", "pipe:1"])
        .output()
        .unwrap();
    assert!(output.status.success() && output.stdout.len() >= 2 * SAMPLE_RATE as usize);
}

#[test]
fn the_returning_picture_does_not_fill_the_camera_gap() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = cfg(Mode::Video);
    plan.video_mic = true;
    let size = plan.prefs.resolution.bytes();
    let mut draft = Draft::new(dir.path(), plan).unwrap();
    draft
        .frame(&bytes::Bytes::from(vec![0; size]), || false)
        .unwrap();
    draft.audio(&vec![0; SAMPLE_RATE as usize * 2]).unwrap();
    draft
        .frame(&bytes::Bytes::from(vec![255; size]), || false)
        .unwrap();
    let take = draft.finish(None).unwrap();
    assert!(take.problem.is_none());
    let decoded = Command::new("/usr/bin/ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(take.path)
        .args([
            "-vf",
            "scale=1:1",
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    assert_eq!(decoded.stdout.len(), FPS as usize + 1);
    assert!(decoded.stdout[..FPS as usize].iter().all(|v| *v < 20));
    assert!(decoded.stdout[FPS as usize] > 230);
}
