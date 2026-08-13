//! Machine à états (`Idle → Recording → Transcribing → Idle`) et
//! orchestration du pipeline complet : capture, VAD/segmentation,
//! transcription, post-traitement, bus d'événements, sortie texte,
//! persistance.
//!
//! Chaque session non vide est enregistrée en historique SQLite, avec son WAV
//! si la conservation audio est activée.
//!
//! [`Daemon`] est le point d'entrée réutilisable. `apps/wf-app` l'embarque
//! directement — appels en fonction et abonnement au bus d'événements pour la
//! barre flottante — tout en servant aussi le socket Unix pour `wf-cli`
//! (déclenchement externe par raccourci). [`run`] reste le point d'entrée du
//! binaire de test headless (`examples/daemon.rs`).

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

/// Poignée sur un daemon initialisé : moteur de transcription amorcé,
/// presse-papier et historique ouverts, bus d'événements prêt. Bon marché à
/// cloner (un seul `Arc` interne) ; toutes les instances clonées partagent
/// le même état.
#[derive(Clone)]
pub struct Daemon {
    shared: Arc<Shared>,
}

impl Daemon {
    /// Charge la config, construit et amorce le moteur de transcription (chargé
    /// au démarrage, gardé en RAM), ouvre le presse-papier et l'historique. Ne
    /// sert pas encore l'IPC : voir [`Daemon::serve_ipc`].
    pub async fn init() -> DaemonResult<Self> {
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

        let store = wf_store::Store::open(
            &wf_core::paths::database_file()?,
            wf_core::paths::recordings_dir()?,
        )?;

        let (event_tx, _) = broadcast::channel(64);

        Ok(Self {
            shared: Arc::new(Shared {
                config: Mutex::new(config),
                state: Arc::new(Mutex::new(DaemonState::Idle)),
                current_session: Mutex::new(None),
                engine,
                post_processor,
                clipboard,
                store,
                event_tx,
            }),
        })
    }

    /// Sert le socket IPC (`wf-cli` reste le déclencheur externe par
    /// raccourci). Ne rend la main qu'en cas d'erreur fatale ; à lancer dans sa
    /// propre tâche par un appelant qui embarque aussi des fenêtres, ou
    /// directement par un binaire headless comme [`run`].
    pub async fn serve_ipc(&self) -> DaemonResult<()> {
        let daemon = self.clone();
        wf_ipc::server::serve(move |request| {
            let daemon = daemon.clone();
            async move { daemon.handle_request(request).await }
        })
        .await?;
        Ok(())
    }

    /// Abonnement au bus d'événements (changements d'état, niveau RMS, segment
    /// transcrit, session terminée, texte copié, erreur) : c'est ce que la
    /// barre flottante consomme pour s'animer en direct.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.shared.event_tx.subscribe()
    }

    /// Traite une requête (même logique que celle servie sur le socket Unix),
    /// pour un appelant embarqué en process qui veut piloter le daemon sans
    /// passer par l'IPC (ex : le bouton d'enregistrement de la barre
    /// flottante).
    pub async fn handle_request(&self, request: Request) -> Response {
        match request {
            Request::Ping => Response::Pong,

            Request::ReloadConfig => match Config::load_or_init() {
                Ok(new_config) => {
                    *self.shared.config.lock().await = new_config;
                    Response::Ok
                }
                Err(err) => Response::Error {
                    message: err.to_string(),
                },
            },

            Request::Status => Response::State {
                state: *self.shared.state.lock().await,
            },

            Request::Start => self.start_session().await,
            Request::Stop => self.stop_session().await,

            Request::Toggle => {
                let current = *self.shared.state.lock().await;
                match current {
                    DaemonState::Idle => self.start_session().await,
                    DaemonState::Recording | DaemonState::Transcribing => {
                        self.stop_session().await
                    }
                }
            }
        }
    }

    async fn start_session(&self) -> Response {
        let mut state_guard = self.shared.state.lock().await;
        if *state_guard != DaemonState::Idle {
            // Une session est déjà en cours : opération idempotente (une
            // seule session à la fois, contrat de la machine à états).
            return Response::State {
                state: *state_guard,
            };
        }

        let config = self.shared.config.lock().await.clone();
        let deps = session::SessionDeps {
            engine: Arc::clone(&self.shared.engine),
            post_processor: Arc::clone(&self.shared.post_processor),
            clipboard: self.shared.clipboard.clone(),
            store: self.shared.store.clone(),
            event_tx: self.shared.event_tx.clone(),
            state: Arc::clone(&self.shared.state),
        };

        match session::start(&config, deps) {
            Ok(handle) => {
                *self.shared.current_session.lock().await = Some(handle);
                *state_guard = DaemonState::Recording;
                let _ = self.shared.event_tx.send(Event::StateChanged {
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

    async fn stop_session(&self) -> Response {
        let mut state_guard = self.shared.state.lock().await;
        if *state_guard != DaemonState::Recording {
            return Response::State {
                state: *state_guard,
            };
        }

        if let Some(handle) = &*self.shared.current_session.lock().await {
            handle.request_stop();
        }

        // Arrêt non bloquant : la finalisation (transcription des derniers
        // segments en attente, copie presse-papier) continue en tâche de fond
        // dans le worker de la session ; on répond immédiatement.
        *state_guard = DaemonState::Transcribing;
        let _ = self.shared.event_tx.send(Event::StateChanged {
            state: DaemonState::Transcribing,
        });
        Response::State {
            state: DaemonState::Transcribing,
        }
    }
}

/// Point d'entrée du binaire headless (`examples/daemon.rs`) : initialise le
/// daemon et sert l'IPC jusqu'à erreur fatale. `apps/wf-app` utilise
/// [`Daemon::init`] et [`Daemon::serve_ipc`] séparément pour embarquer aussi
/// des fenêtres dans le même process.
pub async fn run() -> DaemonResult<()> {
    let daemon = Daemon::init().await?;
    daemon.serve_ipc().await
}
