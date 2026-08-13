//! Machine à états (`Idle → Recording → Transcribing → Idle`) et
//! orchestration du pipeline complet : capture, VAD/segmentation,
//! transcription, post-traitement, bus d'événements, sortie texte,
//! persistance.
//!
//! Chaque session non vide est enregistrée en historique SQLite, avec son WAV
//! si la conservation audio est activée. La barre flottante reste à venir.

mod clipboard;
mod error;
mod session;

use std::sync::Arc;
use std::time::Instant;

use tokio::sync::{broadcast, Mutex};
use tracing::{error, info};

pub use error::{DaemonError, DaemonResult};
use wf_core::config::Config;
use wf_core::events::{DaemonState, Event};
use wf_ipc::protocol::{Request, Response};
use wf_post::PostProcessor;
use wf_stt::SttEngine;

use clipboard::ClipboardHandle;

struct Shared {
    config: Mutex<Config>,
    state: Arc<Mutex<DaemonState>>,
    current_session: Mutex<Option<session::SessionHandle>>,
    engine: Arc<dyn SttEngine>,
    post_processor: Arc<dyn PostProcessor>,
    clipboard: Option<ClipboardHandle>,
    store: wf_store::Store,
    event_tx: broadcast::Sender<Event>,
}

/// Démarre le daemon : charge la config, construit et amorce le moteur de
/// transcription (chargé au démarrage, gardé en RAM), initialise le
/// presse-papier et l'état, sert l'IPC. Ne rend la main qu'en cas d'erreur
/// fatale.
pub async fn run() -> DaemonResult<()> {
    let config = Config::load_or_init()?;

    info!(backend = ?config.stt.backend, "construction du moteur de transcription");
    let engine: Arc<dyn SttEngine> = Arc::from(wf_stt::build_engine(&config.stt)?);
    let warmup_started = Instant::now();
    engine.warmup().await?;
    info!(
        elapsed_s = warmup_started.elapsed().as_secs_f64(),
        "warmup terminé"
    );

    let post_processor: Arc<dyn PostProcessor> = Arc::new(wf_post::Passthrough);

    let clipboard = if config.output.clipboard {
        Some(ClipboardHandle::new()?)
    } else {
        None
    };

    let store = wf_store::Store::open(&wf_core::paths::database_file()?, wf_core::paths::recordings_dir()?)?;

    let (event_tx, _) = broadcast::channel(64);

    let shared = Arc::new(Shared {
        config: Mutex::new(config),
        state: Arc::new(Mutex::new(DaemonState::Idle)),
        current_session: Mutex::new(None),
        engine,
        post_processor,
        clipboard,
        store,
        event_tx,
    });

    wf_ipc::server::serve(move |request| {
        let shared = Arc::clone(&shared);
        async move { handle_request(request, shared).await }
    })
    .await?;

    Ok(())
}

async fn handle_request(request: Request, shared: Arc<Shared>) -> Response {
    match request {
        Request::Ping => Response::Pong,

        Request::ReloadConfig => match Config::load_or_init() {
            Ok(new_config) => {
                *shared.config.lock().await = new_config;
                Response::Ok
            }
            Err(err) => Response::Error {
                message: err.to_string(),
            },
        },

        Request::Status => Response::State {
            state: *shared.state.lock().await,
        },

        Request::Start => start_session(&shared).await,
        Request::Stop => stop_session(&shared).await,

        Request::Toggle => {
            let current = *shared.state.lock().await;
            match current {
                DaemonState::Idle => start_session(&shared).await,
                DaemonState::Recording | DaemonState::Transcribing => stop_session(&shared).await,
            }
        }
    }
}

async fn start_session(shared: &Arc<Shared>) -> Response {
    let mut state_guard = shared.state.lock().await;
    if *state_guard != DaemonState::Idle {
        // Une session est déjà en cours : opération idempotente (une seule
        // session à la fois, contrat de la machine à états).
        return Response::State {
            state: *state_guard,
        };
    }

    let config = shared.config.lock().await.clone();
    let deps = session::SessionDeps {
        engine: Arc::clone(&shared.engine),
        post_processor: Arc::clone(&shared.post_processor),
        clipboard: shared.clipboard.clone(),
        store: shared.store.clone(),
        event_tx: shared.event_tx.clone(),
        state: Arc::clone(&shared.state),
    };

    match session::start(&config, deps) {
        Ok(handle) => {
            *shared.current_session.lock().await = Some(handle);
            *state_guard = DaemonState::Recording;
            let _ = shared.event_tx.send(Event::StateChanged {
                state: DaemonState::Recording,
            });
            Response::State {
                state: DaemonState::Recording,
            }
        }
        Err(err) => {
            error!(error = %err, "impossible de démarrer la session");
            Response::Error {
                message: err.to_string(),
            }
        }
    }
}

async fn stop_session(shared: &Arc<Shared>) -> Response {
    let mut state_guard = shared.state.lock().await;
    if *state_guard != DaemonState::Recording {
        return Response::State {
            state: *state_guard,
        };
    }

    if let Some(handle) = &*shared.current_session.lock().await {
        handle.request_stop();
    }

    // Arrêt non bloquant : la finalisation (transcription des derniers segments
    // en attente, copie presse-papier) continue en tâche de fond dans le worker
    // de la session ; on répond immédiatement.
    *state_guard = DaemonState::Transcribing;
    let _ = shared.event_tx.send(Event::StateChanged {
        state: DaemonState::Transcribing,
    });
    Response::State {
        state: DaemonState::Transcribing,
    }
}
