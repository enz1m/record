use super::{Problem, Stage, Transcript, sound};
use crate::model::Take;
use enzui_ai::{Audio, Client, Event, Options, State, capability::TRANSCRIPTION};
use iced::futures::StreamExt;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::timeout;
use zbus::{Connection, fdo::DBusProxy, names::OwnedUniqueName};

fn desktop(value: &str) -> bool {
    value
        .split(':')
        .any(|s| s.eq_ignore_ascii_case("enzui") || s.eq_ignore_ascii_case("enzimos"))
}

pub(crate) fn supported() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|v| desktop(&v))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub bytes: u64,
    pub seconds: u64,
    pub timeout_ms: u64,
}
impl Limits {
    fn permits(&self, n: u64) -> bool {
        n > 0 && n <= self.bytes && n <= self.seconds.saturating_mul(32000) && n <= sound::MAX_PCM
    }
}
fn ready(caps: &enzui_ai::Capabilities) -> Result<Limits, Problem> {
    let c = caps.get(TRANSCRIPTION).ok_or(Problem::Offline)?;
    if c.state == State::Denied {
        return Err(Problem::Denied);
    }
    // The supervisor's configured speech path reports ready without a catalog model object.
    if c.state != State::Ready
        || c.version != 1
        || c.model.as_ref().is_some_and(|m| m.id.trim().is_empty())
    {
        return Err(Problem::Offline);
    }
    let limit = |name: &str, default: u64| c.limits.u64(name).unwrap_or(default).min(default);
    let limits = Limits {
        bytes: limit("max_encoded_bytes", sound::MAX_PCM),
        seconds: limit("max_seconds", sound::SECONDS),
        timeout_ms: limit("max_timeout_ms", 120_000),
    };
    if limits.seconds == 0 || limits.bytes < 2 || limits.timeout_ms < 1000 {
        return Err(Problem::Offline);
    }
    Ok(limits)
}
struct Service {
    conn: Connection,
    owner: OwnedUniqueName,
    client: Client,
    limits: Limits,
}

fn lost<T>(_: T) -> Problem {
    Problem::Offline
}
async fn owner(bus: &DBusProxy<'_>) -> Result<OwnedUniqueName, Problem> {
    bus.get_name_owner(enzui_ai::BUS_NAME.try_into().map_err(lost)?)
        .await
        .map_err(lost)
}
async fn connect() -> Result<Service, Problem> {
    let connect = async {
        let conn = Connection::session().await.map_err(lost)?;
        let bus = DBusProxy::new(&conn).await.map_err(lost)?;
        let name = owner(&bus).await?;
        let client = Client::with_connection(conn.clone());
        let limits = ready(&client.capabilities().await.map_err(map_error)?)?;
        if owner(&bus).await? != name {
            return Err(Problem::Offline);
        }
        Ok(Service {
            conn,
            owner: name,
            client,
            limits,
        })
    };
    timeout(Duration::from_secs(3), connect)
        .await
        .map_err(lost)?
}

pub(crate) async fn probe() -> Option<Limits> {
    if streaming_socket().is_some() {
        return Some(Limits {
            bytes: sound::MAX_PCM,
            seconds: sound::SECONDS,
            timeout_ms: 120_000,
        });
    }
    connect().await.ok().map(|s| s.limits)
}

#[cfg(not(test))]
fn streaming_socket() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("enzimos-streaming-speech/service.sock"))
        .filter(|p| p.exists())
}

#[cfg(test)]
tokio::task_local! {
    static STREAMING_SOCKET: PathBuf;
}

#[cfg(test)]
fn streaming_socket() -> Option<PathBuf> {
    STREAMING_SOCKET.try_with(Clone::clone).ok()
}

#[derive(Default)]
struct SocketState {
    socket: Option<UnixStream>,
    cancelled: bool,
}

type SharedSocket = Arc<Mutex<SocketState>>;

pub(crate) struct CancelSocket(SharedSocket);

impl Drop for CancelSocket {
    fn drop(&mut self) {
        let socket = {
            let mut state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.cancelled = true;
            state.socket.take()
        };
        if let Some(socket) = socket {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

struct SocketWorker(SharedSocket);

impl SocketWorker {
    fn register(&self, socket: &UnixStream) -> Result<(), Problem> {
        let clone = socket.try_clone().map_err(lost)?;
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.cancelled {
            let _ = socket.shutdown(Shutdown::Both);
            let _ = clone.shutdown(Shutdown::Both);
            return Err(Problem::Cancelled);
        }
        state.socket = Some(clone);
        Ok(())
    }
}

impl Drop for SocketWorker {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .socket
            .take();
    }
}

const MAX_LINE: usize = 32_768;

fn reply_line(reader: &mut impl BufRead) -> Result<Option<String>, Problem> {
    let mut line = Vec::new();
    let read = reader
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(lost)?;
    if read == 0 {
        return Ok(None);
    }
    if line.len() > MAX_LINE {
        return Err(Problem::Failed);
    }
    String::from_utf8(line)
        .map(Some)
        .map_err(|_| Problem::Failed)
}

async fn streaming(
    pcm: Vec<u8>,
    mut report: impl FnMut(Stage) + Send + 'static,
    socket: SharedSocket,
) -> Result<Transcript, Problem> {
    let path = streaming_socket().ok_or(Problem::Offline)?;
    tokio::task::spawn_blocking(move || {
        let cancel = SocketWorker(socket.clone());
        let mut socket = UnixStream::connect(path).map_err(lost)?;
        cancel.register(&socket)?;
        socket
            .set_read_timeout(Some(Duration::from_secs(120)))
            .map_err(lost)?;
        socket
            .set_write_timeout(Some(Duration::from_secs(120)))
            .map_err(lost)?;
        let seconds = pcm.len().div_ceil(32_000).clamp(1, sound::SECONDS as usize) as u8;
        let length = u32::try_from(pcm.len()).map_err(|_| Problem::TooLong)?;
        let mut request = vec![b'b', seconds];
        request.extend_from_slice(&length.to_le_bytes());
        socket.write_all(&request).map_err(lost)?;
        socket.write_all(&pcm).map_err(lost)?;
        drop(pcm);
        socket.shutdown(Shutdown::Write).map_err(lost)?;
        report(Stage::Running);
        let mut reader = BufReader::new(socket);
        let mut complete = None;
        while let Some(mut line) = reply_line(&mut reader)? {
            if line.ends_with('\n') {
                line.pop();
                if line.ends_with('\r') {
                    line.pop();
                }
            }
            let (kind, value) = line.split_once('\t').ok_or(Problem::Failed)?;
            match kind {
                "partial" => {}
                "transcribing" => report(Stage::Running),
                "final" => {
                    complete = Some(Transcript::new(value.trim().to_owned())?);
                    break;
                }
                "error" => {
                    return Err(if value.contains("busy") {
                        Problem::Busy
                    } else {
                        Problem::Failed
                    });
                }
                _ => return Err(Problem::Failed),
            }
        }
        cancel
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .socket
            .take();
        complete.ok_or(Problem::Offline)
    })
    .await
    .map_err(lost)?
}

fn map_error(e: enzui_ai::Error) -> Problem {
    use enzui_ai::Error::*;
    match e {
        Denied => Problem::Denied,
        Busy { .. } => Problem::Busy,
        Cancelled => Problem::Cancelled,
        Disabled | NotInstalled { .. } | Unavailable | Bus(_) => Problem::Offline,
        TooLarge(_) => Problem::TooLong,
        InvalidInput(_) => Problem::Decode,
        Unsupported(_) => Problem::UpdateRequired,
        _ => Problem::Failed,
    }
}
fn progress(p: enzui_ai::Progress) -> Stage {
    match p.phase.as_str() {
        "queued" => Stage::Queued,
        "consent" => Stage::Consent,
        "loading" => Stage::Loading,
        _ => Stage::Running,
    }
}

pub(crate) async fn transcribe(
    take: Take,
    report: impl FnMut(Stage) + Clone + Send + 'static,
) -> Result<Transcript, Problem> {
    let pcm = sound::pcm(take).await?;
    transcribe_pcm(pcm, report, desktop_transcription).await
}

async fn transcribe_pcm<F, Fut>(
    pcm: Vec<u8>,
    report: F,
    desktop: impl FnOnce(Vec<u8>, F) -> Fut,
) -> Result<Transcript, Problem>
where
    F: FnMut(Stage) + Clone + Send + 'static,
    Fut: Future<Output = Result<Transcript, Problem>>,
{
    if streaming_socket().is_some() {
        let socket = SharedSocket::default();
        let _cancel = CancelSocket(socket.clone());
        // Older workers can close after the two-byte header, before the upload finishes.
        let result = timeout(
            Duration::from_secs(120),
            streaming(pcm.clone(), report.clone(), socket),
        )
        .await
        .map_err(|_| Problem::Timeout)?;
        match result {
            Err(Problem::Offline | Problem::Failed | Problem::Busy) => {}
            other => return other,
        }
    }
    desktop(pcm, report).await.map_err(|problem| match problem {
        Problem::Offline | Problem::Failed | Problem::Timeout => Problem::UpdateRequired,
        other => other,
    })
}

async fn desktop_transcription(
    pcm: Vec<u8>,
    mut report: impl FnMut(Stage),
) -> Result<Transcript, Problem> {
    let service = connect().await?;
    let action = async {
        let bus = DBusProxy::new(&service.conn).await.map_err(lost)?;
        let mut loss = bus
            .receive_name_owner_changed_with_args(&[(0, enzui_ai::BUS_NAME)])
            .await
            .map_err(lost)?;
        if !service.limits.permits(pcm.len() as u64) {
            return Err(Problem::TooLong);
        }
        let audio = Audio::from_pcm_s16le(16_000, 1, &pcm).map_err(|_| Problem::Decode)?;
        drop(pcm);
        if owner(&bus).await? != service.owner {
            return Err(Problem::Offline);
        }
        let work = async {
            let opt = Options::new()
                .language("auto")
                .timeout(Duration::from_millis(service.limits.timeout_ms));
            let mut pending = service
                .client
                .transcribe(audio, opt)
                .await
                .map_err(map_error)?;
            let mut stage = Stage::Queued;
            report(stage);
            loop {
                match pending.next_event().await {
                    Event::Progress(p) => {
                        let next = progress(p);
                        if next != stage {
                            stage = next;
                            report(next)
                        }
                    }
                    Event::Done(r) => return Transcript::new(r.map_err(map_error)?.text),
                }
            }
        };
        tokio::select! {
            biased;
            _=loss.next()=>Err(Problem::Offline),
            result=work=>result,
        }
    };
    timeout(
        Duration::from_millis(service.limits.timeout_ms + 12_000),
        action,
    )
    .await
    .map_err(|_| Problem::Timeout)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use enzui_ai::{Capabilities, Capability, ModelInfo, Results};
    fn cap(state: State) -> Capabilities {
        let item = Capability {
            state,
            version: 1,
            languages: vec![],
            quality: String::new(),
            speed: String::new(),
            model: None,
            download_bytes: None,
            limits: Results::default(),
        };
        [(TRANSCRIPTION.into(), item)].into_iter().collect()
    }
    #[test]
    fn existing_session_and_actual_capability_must_agree() {
        assert!(desktop("enzUI:Hyprland"));
        assert!(!desktop("GNOME") && !desktop("Hyprland") && !desktop("notenzui"));
        for s in [
            State::Disabled,
            State::Installable,
            State::Denied,
            State::Unavailable,
            State::Other("unknown".into()),
        ] {
            assert!(ready(&cap(s)).is_err())
        }
        assert!(ready(&Default::default()).is_err());
        let mut data = cap(State::Ready);
        assert!(ready(&data).is_ok_and(|l| l.permits(1_920_000) && !l.permits(1_920_002)));
        let Some(c) = data.get_mut(TRANSCRIPTION) else {
            panic!()
        };
        c.model = Some(ModelInfo::default());
        assert!(ready(&data).is_err());
        let Some(c) = data.get_mut(TRANSCRIPTION) else {
            panic!()
        };
        c.model = Some(ModelInfo {
            id: "local".into(),
            ..Default::default()
        });
        c.limits.0.insert("max_seconds".into(), 4u32.into());
        assert!(ready(&data).is_ok_and(|l| l.permits(128_000) && !l.permits(128_002)));
        let Some(c) = data.get_mut(TRANSCRIPTION) else {
            panic!()
        };
        c.version = 2;
        assert!(ready(&data).is_err());
    }
    #[test]
    fn cancelling_the_socket_guard_wakes_a_blocked_reader() {
        let (mut blocked, mut peer) = UnixStream::pair().unwrap();
        let shared = SharedSocket::default();
        let worker = SocketWorker(shared.clone());
        worker.register(&blocked).unwrap();
        let cancel = CancelSocket(shared);
        let finished = std::thread::spawn(move || {
            let mut reply = [0];
            blocked.read_exact(&mut reply).unwrap_err()
        });
        drop(cancel);
        finished.join().unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn cancelling_a_non_reading_server_interrupts_the_saved_audio_upload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("speech.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let (close_tx, close_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            close_rx.recv().unwrap();
            let mut byte = [0];
            let _ = (&stream).read(&mut byte);
        });
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let cancelled = runtime.block_on(async {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let socket = SharedSocket::default();
            let _cancel = CancelSocket(socket.clone());
            let request =
                STREAMING_SOCKET.scope(path, streaming(vec![0; 1_920_000], |_| {}, socket.clone()));
            let waiting = tokio::spawn(super::super::until_cancelled(rx, request));
            while socket.lock().unwrap().socket.is_none() {
                tokio::task::yield_now().await;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert!(!waiting.is_finished());
            tx.send(()).unwrap();
            waiting.await.unwrap().is_none()
        });
        close_tx.send(()).unwrap();
        assert!(cancelled);
        server.join().unwrap();
    }

    #[test]
    fn cancelling_during_upload_wakes_the_worker_and_late_registration_is_rejected() {
        let (mut blocked, mut peer) = UnixStream::pair().unwrap();
        let shared = SharedSocket::default();
        let worker = SocketWorker(shared.clone());
        worker.register(&blocked).unwrap();
        let cancel = CancelSocket(shared.clone());
        let finished = std::thread::spawn(move || {
            let payload = vec![0; 4096];
            blocked
                .set_write_timeout(Some(Duration::from_secs(120)))
                .unwrap();
            blocked.write_all(&payload).unwrap_err()
        });
        drop(cancel);
        finished.join().unwrap();
        let mut byte = [0];
        assert_eq!(peer.read(&mut byte).unwrap(), 0);

        let shared = SharedSocket::default();
        drop(CancelSocket(shared.clone()));
        let worker = SocketWorker(shared.clone());
        let (socket, _) = UnixStream::pair().unwrap();
        assert_eq!(worker.register(&socket), Err(Problem::Cancelled));
    }

    #[test]
    fn transcript_lines_stop_at_the_bound_without_a_newline() {
        let oversized = vec![b'x'; MAX_LINE + 1];
        let mut reader = BufReader::new(oversized.as_slice());
        assert_eq!(reply_line(&mut reader), Err(Problem::Failed));
        let mut reader = BufReader::new(b"final\tbounded".as_slice());
        assert_eq!(
            reply_line(&mut reader).unwrap().as_deref(),
            Some("final\tbounded")
        );
    }

    #[test]
    fn saved_audio_streams_to_the_resident_service_without_a_microphone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("speech.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut header = [0u8; 6];
            std::io::Read::read_exact(&mut stream, &mut header).unwrap();
            assert_eq!(&header[..2], &[b'b', 1]);
            let length = u32::from_le_bytes(header[2..].try_into().unwrap()) as usize;
            let mut pcm = vec![0; length];
            std::io::Read::read_exact(&mut stream, &mut pcm).unwrap();
            assert_eq!(pcm, vec![1, 0, 2, 0]);
            stream
                .write_all(b"transcribing\t\npartial\tDraft\nfinal\tFinal words\n")
                .unwrap();
        });
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(STREAMING_SOCKET.scope(path, async {
                transcribe_pcm(
                    vec![1, 0, 2, 0],
                    |_| {},
                    |_, _| async { panic!("successful streaming must not submit another request") },
                )
                .await
            }));
        server.join().unwrap();
        assert_eq!(result.unwrap().plain(), "Final words");
    }

    #[tokio::test]
    async fn rejected_saved_audio_reaches_desktop_with_the_original_samples() {
        for early_close in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("speech.sock");
            let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut header = [0; 2];
                stream.read_exact(&mut header).unwrap();
                assert_eq!(header, [b'b', 12]);
                if !early_close {
                    std::io::copy(&mut stream, &mut std::io::sink()).unwrap();
                    stream
                        .write_all(b"error\tInvalid capture request\n")
                        .unwrap();
                }
            });
            let pcm = vec![42; 384_000];
            let result = STREAMING_SOCKET
                .scope(
                    path,
                    transcribe_pcm(
                        pcm,
                        |_| {},
                        |audio, _| async move {
                            assert_eq!(audio, vec![42; 384_000]);
                            Transcript::new("Desktop transcript".into())
                        },
                    ),
                )
                .await;
            server.join().unwrap();
            assert_eq!(result.unwrap().plain(), "Desktop transcript");
        }
    }

    #[tokio::test]
    async fn unsupported_desktop_request_after_rejection_suggests_an_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("speech.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            std::io::copy(&mut stream, &mut std::io::sink()).unwrap();
            stream
                .write_all(b"error\tInvalid capture request\n")
                .unwrap();
        });
        let result = STREAMING_SOCKET
            .scope(
                path,
                transcribe_pcm(
                    vec![1, 0],
                    |_| {},
                    |_, _| async {
                        Err(map_error(enzui_ai::Error::Unsupported("language".into())))
                    },
                ),
            )
            .await;
        server.join().unwrap();
        assert_eq!(result.unwrap_err(), Problem::UpdateRequired);
        assert_eq!(
            map_error(enzui_ai::Error::InvalidInput("audio".into())),
            Problem::Decode
        );
    }

    #[tokio::test]
    async fn unavailable_transcription_suggests_an_update_but_respects_consent() {
        for (error, expected) in [
            (Problem::Offline, Problem::UpdateRequired),
            (Problem::Failed, Problem::UpdateRequired),
            (Problem::Denied, Problem::Denied),
            (Problem::Cancelled, Problem::Cancelled),
        ] {
            let result = transcribe_pcm(vec![1, 0], |_| {}, |_, _| async { Err(error) }).await;
            assert_eq!(result.unwrap_err(), expected);
        }
    }

    #[test]
    fn private_errors_never_echo_raw_diagnostics() {
        assert_eq!(map_error(enzui_ai::Error::Denied), Problem::Denied);
        assert_eq!(map_error(enzui_ai::Error::Cancelled), Problem::Cancelled);
        assert_eq!(map_error(enzui_ai::Error::Unavailable), Problem::Offline);
        let message = map_error(enzui_ai::Error::Internal {
            reason: "diagnostic".into(),
            message: "private example".into(),
        });
        assert!(!message.label().contains("private example"));
        assert_eq!(
            progress(enzui_ai::Progress {
                phase: "consent".into(),
                fraction: -1.
            }),
            Stage::Consent
        );
        assert_eq!(
            progress(enzui_ai::Progress {
                phase: "loading".into(),
                fraction: 0.3
            }),
            Stage::Loading
        );
    }
}
