//! Camera access and bounded RGBA packet production through PipeWire.
use crate::{
    model::*,
    pipeline::{InputEvent, Packet, Reader, Result},
};
use ashpd::desktop::camera;
use libspa::pod::Pod;
use pipewire::{self as pw, properties::properties, spa};
use std::{
    io::Cursor,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, sync_channel},
    },
    thread,
};

fn portal_problem(err: &ashpd::Error) -> Problem {
    use ashpd::Error;
    match err {
        Error::Response(ashpd::desktop::ResponseError::Cancelled)
        | Error::Portal(ashpd::PortalError::NotAllowed(_) | ashpd::PortalError::Cancelled(_)) => {
            Problem::CameraDenied
        }
        _ => Problem::CameraAbsent,
    }
}

fn access(cancel: &AtomicBool) -> Result<(std::os::fd::OwnedFd, Vec<camera::Stream>)> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Problem::Backend)?
        .block_on(async {
            let cancelled = || async {
                while !cancel.load(Ordering::Acquire) {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            };
            let portal = tokio::select! {
                result = camera::Camera::new() => result.map_err(|e| portal_problem(&e))?,
                _ = cancelled() => return Err(Problem::Disconnected),
            };
            let request = tokio::select! {
                result = portal.request_access(Default::default()) => result.map_err(|e| portal_problem(&e))?,
                _ = cancelled() => return Err(Problem::Disconnected),
            };
            request.response().map_err(|e| portal_problem(&e))?;
            let present = tokio::select! {
                result = portal.is_present() => result.map_err(|e| portal_problem(&e))?,
                _ = cancelled() => return Err(Problem::Disconnected),
            };
            if !present {
                return Err(Problem::CameraAbsent);
            }
            let fd = tokio::select! {
                result = portal.open_pipe_wire_remote(Default::default()) => result.map_err(|e| portal_problem(&e))?,
                _ = cancelled() => return Err(Problem::Disconnected),
            };
            let remote = fd.try_clone().map_err(|_| Problem::Backend)?;
            tokio::select! {
                result = camera::pipewire_streams(remote) => Ok((fd, result.map_err(|_| Problem::CameraAbsent)?)),
                _ = cancelled() => Err(Problem::Disconnected),
            }
        })
}

fn source(stream: &camera::Stream) -> Source {
    let properties = stream.properties();
    let get = |keys: [&str; 3]| {
        keys.into_iter()
            .find_map(|key| properties.get(key).cloned())
    };
    let id = get(["node.name", "object.serial", "node.description"]).unwrap_or_default();
    let name = get(["node.description", "node.nick", "node.name"]).unwrap_or_default();
    Source {
        name: name.trim_end_matches(" (V4L2)").to_owned(),
        id,
    }
}

fn pod(value: &spa::pod::Value) -> Result<Vec<u8>> {
    let bytes = spa::pod::serialize::PodSerializer::serialize(Cursor::new(Vec::new()), value)
        .map_err(|_| Problem::Backend)?
        .0
        .into_inner();
    if Pod::from_bytes(&bytes).is_some() {
        Ok(bytes)
    } else {
        Err(Problem::Backend)
    }
}

fn format_pod(resolution: Resolution) -> Result<Vec<u8>> {
    use spa::{
        param::video::VideoFormat,
        param::{ParamType, format::*},
        pod::*,
        utils::*,
    };
    let (width, height) = resolution.dims();
    let format = pod(&Value::Object(object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::RGBA,
            VideoFormat::RGBA,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::BGRx,
            VideoFormat::ARGB,
            VideoFormat::ABGR,
            VideoFormat::RGB,
            VideoFormat::BGR
        ),
        property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle { width, height },
            Rectangle {
                width: 1,
                height: 1
            },
            Rectangle {
                width: 4096,
                height: 4096
            }
        ),
        property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 24, denom: 1 },
            Fraction { num: 24, denom: 1 },
            Fraction { num: 120, denom: 1 }
        ),
    )))?;
    Ok(format)
}

#[derive(Clone, Copy, Debug)]
struct Format {
    kind: spa::param::video::VideoFormat,
    width: u32,
    height: u32,
    target: Resolution,
}

#[derive(Clone, Copy, Debug)]
struct BufferView<'a> {
    bytes: &'a [u8],
    stride: i32,
}

fn frame(data: &BufferView<'_>, format: Format, out: &mut Vec<u8>) -> Result<()> {
    use spa::param::video::VideoFormat;
    if format.width == 0 || format.height == 0 || format.width > 4096 || format.height > 4096 {
        return Err(Problem::Backend);
    }
    let channels = match format.kind {
        VideoFormat::RGB | VideoFormat::BGR => 3,
        VideoFormat::RGBA
        | VideoFormat::BGRA
        | VideoFormat::RGBx
        | VideoFormat::BGRx
        | VideoFormat::ARGB
        | VideoFormat::ABGR => 4,
        _ => return Err(Problem::Backend),
    };
    let stride = if data.stride == 0 {
        (format.width as usize)
            .checked_mul(channels)
            .ok_or(Problem::Backend)?
    } else {
        usize::try_from(data.stride).map_err(|_| Problem::Backend)?
    };
    let row = (format.width as usize)
        .checked_mul(channels)
        .ok_or(Problem::Backend)?;
    if stride < row {
        return Err(Problem::Backend);
    }
    let last = (format.height as usize - 1)
        .checked_mul(stride)
        .and_then(|n| n.checked_add(row))
        .ok_or(Problem::Backend)?;
    if data.bytes.len() < last {
        return Err(Problem::Backend);
    }
    let (tw, th) = format.target.dims();
    let target_w = tw as usize;
    let target_h = th as usize;
    let source_w = format.width as usize;
    let source_h = format.height as usize;
    let scale = (target_w * source_h).cmp(&(target_h * source_w));
    let crop_w = if scale == std::cmp::Ordering::Less {
        source_h * target_w / target_h
    } else {
        source_w
    };
    let crop_h = if scale == std::cmp::Ordering::Greater {
        source_w * target_h / target_w
    } else {
        source_h
    };
    let crop_x = (source_w - crop_w) / 2;
    let crop_y = (source_h - crop_h) / 2;
    let (red, green, blue) = match format.kind {
        VideoFormat::RGBA | VideoFormat::RGBx | VideoFormat::RGB => (0, 1, 2),
        VideoFormat::BGRA | VideoFormat::BGRx | VideoFormat::BGR => (2, 1, 0),
        VideoFormat::ARGB => (1, 2, 3),
        VideoFormat::ABGR => (3, 2, 1),
        _ => return Err(Problem::Backend),
    };
    let opaque = !matches!(format.kind, VideoFormat::RGBA | VideoFormat::BGRA);
    out.resize(format.target.bytes(), 0);
    for y in 0..target_h {
        let sy = crop_y + y * crop_h / target_h;
        let row = &data.bytes[sy * stride..];
        for x in 0..target_w {
            let sx = crop_x + x * crop_w / target_w;
            let src = &row[sx * channels..];
            let dst = &mut out[(y * target_w + x) * 4..][..4];
            dst[..3].copy_from_slice(&[src[red], src[green], src[blue]]);
            dst[3] = if opaque { 255 } else { src[3] };
        }
    }
    Ok(())
}

fn view(data: &mut spa::buffer::Data) -> Result<BufferView<'_>> {
    let chunk = data.chunk();
    if chunk.flags().contains(spa::buffer::ChunkFlags::CORRUPTED) {
        return Err(Problem::Disconnected);
    }
    let offset = usize::try_from(chunk.offset()).map_err(|_| Problem::Backend)?;
    let size = usize::try_from(chunk.size()).map_err(|_| Problem::Backend)?;
    let stride = chunk.stride();
    let end = offset.checked_add(size).ok_or(Problem::Backend)?;
    let bytes = data.data().ok_or(Problem::Backend)?;
    Ok(BufferView {
        bytes: bytes.get(offset..end).ok_or(Problem::Backend)?,
        stride,
    })
}

struct StreamState {
    format: Option<Format>,
}

struct Capture {
    tx: std::sync::mpsc::SyncSender<InputEvent>,
    recycle: std::sync::mpsc::SyncSender<Vec<u8>>,
    spare: Receiver<Vec<u8>>,
    loop_stop_rx: std::sync::mpsc::Receiver<()>,
}

fn run(
    plan: Plan,
    capture: Capture,
    worker: thread::Thread,
    cancel: Arc<AtomicBool>,
) -> Result<()> {
    let Capture {
        tx,
        recycle,
        spare,
        loop_stop_rx,
    } = capture;
    pw::init();
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let (fd, streams) = access(&cancel)?;
    let resolution = plan.prefs.resolution;
    let cameras: Vec<_> = streams.iter().map(source).collect();
    let node = plan
        .prefs
        .camera
        .as_ref()
        .and_then(|chosen| cameras.iter().position(|camera| camera.id == chosen.id))
        .map_or_else(|| streams.first(), |index| streams.get(index))
        .ok_or(Problem::CameraAbsent)?
        .node_id();
    let _ = tx.send(InputEvent::Cameras(crate::pipeline::distinct(cameras)));
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|_| Problem::Backend)?;
    let (loop_tx, loop_rx) = pw::channel::channel();
    let stop = mainloop.clone();
    let _stop = loop_rx.attach(mainloop.loop_(), move |_| stop.quit());

    thread::Builder::new()
        .name("record-camera-stop".into())
        .spawn(move || {
            let _ = loop_stop_rx.recv();
            let _ = loop_tx.send(());
        })
        .map_err(|_| Problem::Backend)?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(|_| Problem::Backend)?;
    let core = context
        .connect_fd(fd, None)
        .map_err(|_| Problem::CameraDenied)?;
    let failure = Arc::new(Mutex::new(Option::<Problem>::None));
    let core_failure = failure.clone();
    let core_stop = mainloop.clone();
    let _core_listener = core
        .add_listener_local()
        .error(move |_, _, _, _| {
            *core_failure
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Problem::Disconnected);
            core_stop.quit();
        })
        .register();
    let stream = pw::stream::StreamBox::new(
        &core,
        "Record camera",
        properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Camera",
            *pw::keys::APP_ID => "dev.enzim.Record",
        },
    )
    .map_err(|_| Problem::Backend)?;
    let stop = mainloop.clone();
    let failed = failure.clone();
    let process_failure = failure.clone();
    let negotiated = tx.clone();
    let negotiate_wake = worker.clone();
    let lost = stop.clone();
    let _listener = stream
        .add_local_listener_with_user_data(StreamState { format: None })
        .state_changed(move |_, _, _, new| {
            if let pw::stream::StreamState::Error(_) = new {
                *failed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some(Problem::Disconnected);
                lost.quit();
            }
        })
        .param_changed(move |_, state, id, param| {
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Some(param) = param else { return };
            let Ok((media, subtype)) = spa::param::format_utils::parse_format(param) else {
                return;
            };
            if media != spa::param::format::MediaType::Video
                || subtype != spa::param::format::MediaSubtype::Raw
            {
                return;
            }
            let mut parsed = spa::param::video::VideoInfoRaw::default();
            if parsed.parse(param).is_err()
                || parsed
                    .flags()
                    .contains(spa::param::video::VideoFlags::MODIFIER)
            {
                return;
            }
            let size = parsed.size();
            state.format = Some(Format {
                kind: parsed.format(),
                width: size.width,
                height: size.height,
                target: resolution,
            });
            let _ = negotiated.send(InputEvent::Negotiated);
            negotiate_wake.unpark();
        })
        .process(move |stream, state| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(format) = state.format else { return };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let mut pixels = match spare.try_recv() {
                Ok(pixels) if pixels.len() == resolution.bytes() => pixels,
                _ => vec![0; resolution.bytes()],
            };
            let result = view(data).and_then(|input| frame(&input, format, &mut pixels));
            if let Err(err) = result {
                *process_failure
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(err);
                stop.quit();
            } else if tx
                .send(InputEvent::Frame(Packet::new(pixels, recycle.clone())))
                .is_err()
            {
                stop.quit();
            }
            worker.unpark();
        })
        .register()
        .map_err(|_| Problem::Backend)?;
    let values = [format_pod(resolution)?];
    let mut pods = values
        .iter()
        .map(|v| Pod::from_bytes(v).ok_or(Problem::Backend))
        .collect::<Result<Vec<_>>>()?;
    stream
        .connect(
            spa::utils::Direction::Input,
            Some(node),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut pods,
        )
        .map_err(|_| Problem::CameraAbsent)?;
    mainloop.run();
    failure
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .map_or(Ok(()), Err)
}

fn launch(
    capture: impl FnOnce(
        std::sync::mpsc::SyncSender<InputEvent>,
        std::sync::mpsc::SyncSender<Vec<u8>>,
        Receiver<Vec<u8>>,
        Receiver<()>,
        Arc<AtomicBool>,
        thread::Thread,
    ) -> Result<()>
    + Send
    + 'static,
) -> Result<Reader> {
    let (tx, rx) = sync_channel(2);
    let (recycle, spare) = sync_channel(1);
    let worker = thread::current();
    let cancel = Arc::new(AtomicBool::new(false));
    let (loop_stop_tx, loop_stop_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let stopping = cancel.clone();
    thread::Builder::new()
        .name("record-camera".into())
        .spawn(move || {
            let terminal = tx.clone();
            let result = capture(tx, recycle, spare, loop_stop_rx, stopping, worker.clone());
            if let Err(err) = result {
                let _ = terminal.send(InputEvent::Failed(err));
            }
            worker.unpark();
            let _ = done_tx.send(());
        })
        .map_err(|_| Problem::Backend)?;
    Ok(Reader::remote(
        rx,
        crate::pipeline::Join::Remote {
            stop: loop_stop_tx,
            done: done_rx,
            cancel,
        },
    ))
}

pub fn start(plan: Plan) -> Result<Reader> {
    launch(move |tx, recycle, spare, stop, cancel, worker| {
        run(
            plan,
            Capture {
                tx,
                recycle,
                spare,
                loop_stop_rx: stop,
            },
            worker,
            cancel,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ashpd::{PortalError, desktop::ResponseError};

    fn next(reader: &mut Reader) -> Result<Option<Packet>> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            match reader.next() {
                Ok(None) if std::time::Instant::now() < deadline => {
                    thread::sleep(std::time::Duration::from_millis(1))
                }
                result => return result,
            }
        }
    }

    #[test]
    fn denial_is_typed_and_permission_wait_has_no_media_timeout() {
        let mut reader = launch(|_, _, _, _, _, _| Err(Problem::CameraDenied)).unwrap();
        assert!(matches!(next(&mut reader), Err(Problem::CameraDenied)));

        let (tx, rx) = sync_channel(4);
        let (stop, _stop_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let mut reader = Reader::remote(
            rx,
            crate::pipeline::Join::Remote {
                stop,
                done: done_rx,
                cancel: Arc::new(AtomicBool::new(false)),
            },
        );
        assert!(reader.until_timeout().is_none());
        assert!(reader.next().unwrap().is_none());
        tx.send(InputEvent::Negotiated).unwrap();
        assert!(reader.next().unwrap().is_none());
        assert!(reader.until_timeout().is_some());
        tx.send(InputEvent::Failed(Problem::CameraDenied)).unwrap();
        assert!(matches!(next(&mut reader), Err(Problem::CameraDenied)));
        let _ = done_tx.send(());
        drop(reader);
    }

    #[test]
    fn revocation_after_a_frame_is_disconnected() {
        let mut reader = launch(|tx, recycle, _, _, _, _| {
            tx.send(InputEvent::Negotiated).unwrap();
            tx.send(InputEvent::Frame(Packet::new(vec![0; 16], recycle)))
                .unwrap();
            Err(Problem::Disconnected)
        })
        .unwrap();
        assert!(next(&mut reader).unwrap().is_some());
        assert!(matches!(next(&mut reader), Err(Problem::Disconnected)));
    }

    #[test]
    fn slow_permission_teardown_releases_the_portal_fd() {
        struct PortalFd {
            _fd: std::os::fd::OwnedFd,
            closed: std::sync::mpsc::Sender<()>,
        }
        impl Drop for PortalFd {
            fn drop(&mut self) {
                let _ = self.closed.send(());
            }
        }
        let (closed, closed_rx) = std::sync::mpsc::channel();
        let (fd, _peer) = rustix::pipe::pipe().unwrap();
        let (opened, opened_rx) = std::sync::mpsc::channel();
        let reader = launch(move |_, _, _, _stop, cancel, _| {
            let _fd = PortalFd { _fd: fd, closed };
            let _ = opened.send(());
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while !cancel.load(Ordering::Acquire) {
                assert!(std::time::Instant::now() < deadline);
                thread::sleep(std::time::Duration::from_millis(5));
            }
            Ok(())
        })
        .unwrap();
        assert!(
            opened_rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .is_ok()
        );
        drop(reader);
        assert!(
            closed_rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .is_ok()
        );
    }

    #[test]
    fn portal_denial_is_not_an_absent_camera() {
        assert_eq!(
            portal_problem(&ashpd::Error::Response(ResponseError::Cancelled)),
            Problem::CameraDenied
        );
        assert_eq!(
            portal_problem(&ashpd::Error::Portal(
                PortalError::NotAllowed(String::new())
            )),
            Problem::CameraDenied
        );
        assert_eq!(
            portal_problem(&ashpd::Error::NoResponse),
            Problem::CameraAbsent
        );
    }

    fn format(kind: spa::param::video::VideoFormat, width: u32, height: u32) -> Format {
        Format {
            kind,
            width,
            height,
            target: Resolution::Standard,
        }
    }

    #[test]
    fn buffer_types_and_cropping_produce_opaque_rgba() {
        use spa::param::video::VideoFormat;
        let formats = [
            (VideoFormat::RGBA, 4, [10, 20, 30, 255]),
            (VideoFormat::BGRA, 4, [30, 20, 10, 255]),
            (VideoFormat::RGBx, 4, [10, 20, 30, 99]),
            (VideoFormat::BGRx, 4, [30, 20, 10, 99]),
            (VideoFormat::ARGB, 4, [99, 10, 20, 30]),
            (VideoFormat::ABGR, 4, [99, 30, 20, 10]),
            (VideoFormat::RGB, 3, [10, 20, 30, 0]),
            (VideoFormat::BGR, 3, [30, 20, 10, 0]),
        ];
        for (kind, channels, sample) in formats {
            let mut bytes = vec![0; 20];
            bytes[..channels].copy_from_slice(&sample[..channels]);
            let mut out = Vec::new();
            frame(
                &BufferView {
                    bytes: &bytes,
                    stride: channels as i32,
                },
                format(kind, 1, 1),
                &mut out,
            )
            .unwrap();
            assert_eq!(&out[..4], &[10, 20, 30, 255]);
            assert!(out.iter().skip(3).step_by(4).all(|a| *a == 255));
        }
    }

    #[test]
    fn alpha_channels_are_preserved() {
        for kind in [
            spa::param::video::VideoFormat::RGBA,
            spa::param::video::VideoFormat::BGRA,
        ] {
            let mut out = Vec::new();
            frame(
                &BufferView {
                    bytes: &[20, 30, 10, 40],
                    stride: 4,
                },
                format(kind, 1, 1),
                &mut out,
            )
            .unwrap();
            assert_eq!(out[3], 40);
        }
    }

    #[test]
    fn wide_sources_are_center_cropped_not_distorted() {
        let mut bytes = Vec::new();
        for _ in 0..480 {
            for _ in 0..213 {
                bytes.extend_from_slice(&[20; 4]);
            }
            for _ in 0..427 {
                bytes.extend_from_slice(&[90; 4]);
            }
        }
        let mut out = Vec::new();
        frame(
            &BufferView {
                bytes: &bytes,
                stride: 2560,
            },
            format(spa::param::video::VideoFormat::RGBA, 640, 480),
            &mut out,
        )
        .unwrap();
        for y in [0, 240, 479] {
            assert_eq!(out[(y * 640) * 4], 20);
            assert_eq!(out[(y * 640 + 639) * 4], 90);
        }
    }

    #[test]
    fn malformed_or_short_buffers_are_rejected() {
        let mut out = vec![0x42; 64];
        let bytes = [0; 16];
        for format in [
            format(spa::param::video::VideoFormat::RGBA, 0, 1),
            format(spa::param::video::VideoFormat::RGBA, 4097, 1),
            format(spa::param::video::VideoFormat::I420, 2, 2),
            format(spa::param::video::VideoFormat::RGBA, 2, 2),
        ] {
            assert_eq!(
                frame(
                    &BufferView {
                        bytes: &bytes,
                        stride: 4
                    },
                    format,
                    &mut out
                ),
                Err(Problem::Backend)
            );
        }
        assert!(out.iter().all(|b| *b == 0x42));
        assert_eq!(
            frame(
                &BufferView {
                    bytes: &[0; 32],
                    stride: 7,
                },
                format(spa::param::video::VideoFormat::RGBA, 2, 2),
                &mut out,
            ),
            Err(Problem::Backend)
        );
    }

    #[test]
    fn buffer_pods_are_complete() {
        let bytes = format_pod(Resolution::Hd).unwrap();
        assert!(Pod::from_bytes(&bytes).is_some());
    }
}
