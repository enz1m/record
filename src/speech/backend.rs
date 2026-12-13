use super::{Problem, Stage, Transcript, sound};
use crate::model::Take;
use enzui_ai::{Audio, Client, Event, Options, State, capability::TRANSCRIPTION};
use iced::futures::StreamExt;
use std::time::Duration;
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
    connect().await.ok().map(|s| s.limits)
}

fn map_error(e: enzui_ai::Error) -> Problem {
    use enzui_ai::Error::*;
    match e {
        Denied => Problem::Denied,
        Busy { .. } => Problem::Busy,
        Cancelled => Problem::Cancelled,
        Disabled | NotInstalled { .. } | Unavailable | Bus(_) => Problem::Offline,
        TooLarge(_) => Problem::TooLong,
        InvalidInput(_) | Unsupported(_) => Problem::Decode,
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
    mut report: impl FnMut(Stage),
) -> Result<Transcript, Problem> {
    let service = connect().await?;
    let action = async {
        let bus = DBusProxy::new(&service.conn).await.map_err(lost)?;
        let mut loss = bus
            .receive_name_owner_changed_with_args(&[(0, enzui_ai::BUS_NAME)])
            .await
            .map_err(lost)?;
        let pcm = sound::pcm(take).await?;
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
