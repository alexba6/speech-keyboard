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
mod engine;
mod error;
mod session;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::{broadcast, Mutex, RwLock};
use tracing::{error, info, warn};

pub use engine::{EngineReport, EngineStats};
pub use error::{DaemonError, DaemonResult};
use wf_core::config::{Config, SttConfig};
use wf_core::events::{DaemonState, EngineState, EngineStatus, Event};
use wf_ipc::protocol::{Request, Response};
use wf_post::PostProcessor;
use wf_stt::SttEngine;

use clipboard::ClipboardHandle;
use engine::{EngineSlot, SharedStats};

struct Shared {
    config: Mutex<Config>,
    state: Arc<Mutex<DaemonState>>,
    current_session: Mutex<Option<session::SessionHandle>>,
    /// Moteur chargé, remplaçable à chaud (voir [`engine`]).
    engine: RwLock<EngineSlot>,
    /// Numéro de la dernière demande de chargement de moteur. Une demande
    /// dont la génération n'est plus la plus récente est abandonnée : chaque
    /// clic dans la liste des modèles en émet une, et charger successivement
    /// tous les modèles survolés serait absurde.
    engine_generation: AtomicU64,
    /// Sérialise les chargements : deux modèles construits en parallèle
    /// doubleraient la pointe mémoire pour un seul résultat conservé.
    engine_build_lock: Mutex<()>,
    post_processor: Arc<dyn PostProcessor>,
    /// `None` quand la copie automatique est désactivée. Sous verrou : le
    /// réglage est modifiable à chaud, et la poignée `arboard` doit vivre
    /// aussi longtemps que la sélection qu'elle possède (voir [`clipboard`]).
    clipboard: Mutex<Option<ClipboardHandle>>,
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
    /// Charge la config, ouvre le presse-papier et l'historique, et lance le
    /// chargement du moteur de transcription (chargé au démarrage, gardé en
    /// RAM). Ne sert pas encore l'IPC : voir [`Daemon::serve_ipc`].
    ///
    /// Le chargement du moteur est lancé **en tâche de fond** et n'est pas
    /// attendu ici, pour deux raisons :
    ///
    /// - un modèle absent du disque ne doit plus rendre l'application
    ///   inutilisable. Cette fonction échouait alors, `apps/wf-app`
    ///   abandonnait sans jamais publier le `Daemon` — et *toutes* les
    ///   commandes de la fenêtre de réglages échouaient avec elle, y compris
    ///   celle qui aurait permis de télécharger le modèle manquant ;
    /// - charger un grand modèle prend plusieurs secondes, pendant
    ///   lesquelles l'interface a besoin d'être vivante et de pouvoir
    ///   annoncer ce qui se passe ([`Daemon::engine_report`]).
    pub async fn init() -> DaemonResult<Self> {
        let config = Config::load_or_init()?;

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

        let daemon = Self {
            shared: Arc::new(Shared {
                state: Arc::new(Mutex::new(DaemonState::Idle)),
                current_session: Mutex::new(None),
                engine: RwLock::new(EngineSlot::loading(&config.stt)),
                engine_generation: AtomicU64::new(0),
                engine_build_lock: Mutex::new(()),
                post_processor,
                clipboard: Mutex::new(clipboard),
                store,
                event_tx,
                config: Mutex::new(config.clone()),
            }),
        };

        daemon.spawn_engine_build(config.stt);
        daemon.spawn_history_purge();
        Ok(daemon)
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

    /// Ce que le daemon a **réellement** chargé en mémoire, avec le débit
    /// constaté depuis ce chargement. C'est ce que la fenêtre de réglages
    /// affiche : la configuration seule ne dit pas si le modèle qu'elle
    /// nomme est chargé, en cours de chargement, ou en échec.
    pub async fn engine_report(&self) -> EngineReport {
        let slot = self.shared.engine.read().await;
        EngineReport {
            status: slot.status.clone(),
            stats: slot.stats(),
        }
    }

    /// Force un rechargement du moteur depuis la configuration courante,
    /// même inchangée : c'est le « réessayer » après un échec (modèle
    /// téléchargé entre-temps, mémoire libérée).
    pub async fn reload_engine(&self) {
        let stt = self.shared.config.lock().await.stt.clone();
        self.spawn_engine_build(stt);
    }

    /// Enregistre une demande de chargement et la traite en tâche de fond.
    /// La génération réserve l'ordre : seule la demande la plus récente sera
    /// menée à terme.
    fn spawn_engine_build(&self, stt: SttConfig) {
        let generation = self.shared.engine_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let daemon = self.clone();
        tokio::spawn(async move { daemon.build_engine(stt, generation).await });
    }

    async fn build_engine(&self, stt: SttConfig, generation: u64) {
        let _build_guard = self.shared.engine_build_lock.lock().await;
        if !self.is_latest_engine_request(generation) {
            // Dépassée pendant l'attente du verrou : ne charge même pas ce
            // modèle, plutôt que de charger puis jeter.
            return;
        }

        let started_at = Instant::now();
        info!(engine = %wf_stt::engine_name(&stt), "chargement du moteur de transcription");
        self.announce_engine_status(engine::status_for(&stt, EngineState::Loading))
            .await;

        // `wf_stt::build_engine` est synchrone et bloque plusieurs secondes
        // sur un grand modèle (lecture du fichier ggml, allocation du
        // contexte whisper.cpp) : hors de l'exécuteur async.
        let build_config = stt.clone();
        let built = tokio::task::spawn_blocking(move || wf_stt::build_engine(&build_config)).await;

        let engine: Arc<dyn SttEngine> = match built {
            Ok(Ok(engine)) => Arc::from(engine),
            Ok(Err(err)) => return self.fail_engine_build(&stt, err.to_string()).await,
            Err(join_err) => {
                return self
                    .fail_engine_build(&stt, DaemonError::TaskJoin(join_err.to_string()).to_string())
                    .await
            }
        };

        // Absorber le coût de la première inférence maintenant plutôt qu'au
        // début de la première dictée. Un warmup qui échoue signale un moteur
        // incapable de transcrire : autant le traiter comme un échec de
        // chargement, tant que le précédent est encore en place.
        if let Err(err) = engine.warmup().await {
            return self.fail_engine_build(&stt, err.to_string()).await;
        }

        if !self.is_latest_engine_request(generation) {
            info!("moteur chargé mais déjà périmé : abandonné au profit de la demande suivante");
            return;
        }

        let load_ms = started_at.elapsed().as_millis() as u64;
        info!(engine = %engine.name(), load_ms, "moteur prêt");
        let status = EngineStatus {
            load_ms: Some(load_ms),
            ..engine::status_for(&stt, EngineState::Ready)
        };
        self.install_engine(engine, status).await;
    }

    async fn fail_engine_build(&self, stt: &SttConfig, message: String) {
        error!(
            engine = %wf_stt::engine_name(stt),
            error = %message,
            "échec du chargement du moteur ; le moteur précédent reste en place"
        );
        let status = EngineStatus {
            message: Some(message.clone()),
            ..engine::status_for(stt, EngineState::Failed)
        };
        self.announce_engine_status(status).await;
        // Doublé en `Error` : c'est ce que la barre flottante affiche, elle
        // ne connaît que cette variante.
        let _ = self.shared.event_tx.send(Event::Error { message });
    }

    fn is_latest_engine_request(&self, generation: u64) -> bool {
        self.shared.engine_generation.load(Ordering::SeqCst) == generation
    }

    /// Publie un état sans toucher au moteur chargé : le précédent reste
    /// utilisable pendant le chargement du suivant, et le reste si ce
    /// chargement échoue.
    async fn announce_engine_status(&self, status: EngineStatus) {
        self.shared.engine.write().await.status = status.clone();
        let _ = self.shared.event_tx.send(Event::EngineStatus { status });
    }

    /// Installe un moteur fraîchement chargé. L'ancien est libéré ici (fin de
    /// son dernier `Arc`, sauf si une session en cours le détient encore —
    /// elle finit alors sa transcription avec, ce qui est le comportement
    /// voulu : on ne change pas de modèle au milieu d'une dictée).
    async fn install_engine(&self, engine: Arc<dyn SttEngine>, status: EngineStatus) {
        {
            let mut slot = self.shared.engine.write().await;
            slot.engine = Some(engine);
            slot.stats = SharedStats::default();
            slot.status = status.clone();
        }
        let _ = self.shared.event_tx.send(Event::EngineStatus { status });
    }

    /// Applique `storage.retention_days` en tâche de fond.
    ///
    /// Ce réglage existait dans la configuration et dans les réglages sans
    /// que rien ne l'applique jamais : les dictées s'accumulaient quel que
    /// soit le délai choisi. Le ménage est fait au démarrage, à chaque
    /// changement de configuration et au début de chaque session — trois
    /// moments fréquents et jamais dans un chemin critique.
    fn spawn_history_purge(&self) {
        let daemon = self.clone();
        tokio::spawn(async move {
            let Some(days) = daemon.shared.config.lock().await.storage.retention_days else {
                return; // conservation indéfinie
            };
            if days == 0 {
                // Un délai nul effacerait tout, y compris la dictée en cours
                // d'écriture : ce n'est jamais ce qui est voulu (l'interface
                // écrit `None` pour « jamais »).
                return;
            }
            let cutoff = wf_core::unix_now() - i64::from(days) * 86_400;
            match daemon.shared.store.purge_older_than(cutoff).await {
                Ok(0) => {}
                Ok(deleted) => info!(deleted, days, "sessions expirées supprimées"),
                Err(err) => warn!(error = %err, "échec de la purge de l'historique"),
            }
        });
    }

    /// Aligne la poignée presse-papier sur `output.clipboard`, modifiable à
    /// chaud comme le reste. Créée à la demande, et libérée quand l'option
    /// est désactivée (ce qui abandonne la sélection X11 possédée par
    /// `arboard`, effet attendu de la désactivation).
    async fn sync_clipboard(&self, enabled: bool) {
        let mut guard = self.shared.clipboard.lock().await;
        match (enabled, guard.is_some()) {
            (true, false) => match ClipboardHandle::new() {
                Ok(handle) => *guard = Some(handle),
                Err(err) => {
                    error!(error = %err, "impossible d'ouvrir le presse-papier");
                    let _ = self.shared.event_tx.send(Event::Error {
                        message: err.to_string(),
                    });
                }
            },
            (false, true) => *guard = None,
            _ => {}
        }
    }

    /// Traite une requête (même logique que celle servie sur le socket Unix),
    /// pour un appelant embarqué en process qui veut piloter le daemon sans
    /// passer par l'IPC (ex : le bouton d'enregistrement de la barre
    /// flottante).
    pub async fn handle_request(&self, request: Request) -> Response {
        match request {
            Request::Ping => Response::Pong,

            // Relire le fichier ne suffit pas : plusieurs réglages sont
            // matérialisés par des objets construits une fois (le moteur
            // chargé en RAM, la poignée presse-papier). Sans les reconstruire
            // ici, changer de modèle ou de backend n'avait aucun effet avant
            // un redémarrage complet de l'application.
            Request::ReloadConfig => match Config::load_or_init() {
                Ok(new_config) => {
                    let previous = {
                        let mut guard = self.shared.config.lock().await;
                        std::mem::replace(&mut *guard, new_config.clone())
                    };

                    if new_config.stt != previous.stt {
                        info!(
                            from = %wf_stt::engine_name(&previous.stt),
                            to = %wf_stt::engine_name(&new_config.stt),
                            "configuration du moteur modifiée : rechargement à chaud"
                        );
                        self.spawn_engine_build(new_config.stt.clone());
                    }
                    if new_config.output.clipboard != previous.output.clipboard {
                        self.sync_clipboard(new_config.output.clipboard).await;
                    }
                    if new_config.storage.retention_days != previous.storage.retention_days {
                        self.spawn_history_purge();
                    }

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

        // Le moteur est capturé ici pour toute la durée de la session : un
        // changement de modèle pendant une dictée ne la coupe pas en deux,
        // elle se termine avec le moteur qui l'a commencée.
        let (engine, stats) = {
            let slot = self.shared.engine.read().await;
            match &slot.engine {
                Some(engine) => (Arc::clone(engine), Arc::clone(&slot.stats)),
                None => {
                    let message = match slot.status.state {
                        EngineState::Loading => format!(
                            "le moteur {} est encore en cours de chargement",
                            slot.status.engine
                        ),
                        _ => slot.status.message.clone().unwrap_or_else(|| {
                            format!("moteur {} indisponible", slot.status.engine)
                        }),
                    };
                    warn!(error = %message, "démarrage refusé : aucun moteur chargé");
                    let _ = self.shared.event_tx.send(Event::Error {
                        message: message.clone(),
                    });
                    return Response::Error { message };
                }
            }
        };

        let config = self.shared.config.lock().await.clone();
        let deps = session::SessionDeps {
            engine,
            stats,
            post_processor: Arc::clone(&self.shared.post_processor),
            clipboard: self.shared.clipboard.lock().await.clone(),
            store: self.shared.store.clone(),
            event_tx: self.shared.event_tx.clone(),
            state: Arc::clone(&self.shared.state),
        };

        self.spawn_history_purge();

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
