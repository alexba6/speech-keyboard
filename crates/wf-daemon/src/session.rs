//! Boucle de session : capture → VAD/segmentation → transcription des segments
//! au fil de l'eau → concaténation → post-traitement final → copie
//! presse-papier → historique.
//!
//! Trois tâches indépendantes, reliées par des canaux :
//! 1. Un **thread dédié** (pas une tâche async) qui possède la capture cpal et
//!    relaie ses trames vers un canal async. La poignée de flux cpal doit vivre
//!    aussi longtemps que la session, donc aussi longtemps que ce thread
//!    tourne. C'est aussi ce thread qui écrit le WAV de session (si la
//!    conservation audio est activée) : chaque trame reçue de cpal y est
//!    ajoutée avant relais, indépendamment des décisions du VAD, pour que le
//!    WAV reflète l'intégralité de la session (silences compris), pas seulement
//!    les segments transcrits.
//! 2. Une tâche async qui consomme les trames, émet le niveau RMS, fait avancer
//!    le segmenteur, et pousse chaque segment clos dans un second canal. Ne
//!    bloque jamais sur la transcription : sinon les trames s'accumuleraient
//!    pendant qu'un segment est en cours de transcription (plusieurs secondes
//!    avec le modèle local par défaut).
//! 3. Un worker de transcription qui reçoit les segments dans l'ordre, les
//!    transcrit un par un (whisper.cpp sérialise de toute façon ses appels),
//!    les concatène, puis finalise la session à la fermeture du canal
//!    (post-traitement `Final`, copie presse-papier, insertion en historique).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, mpsc, Mutex};
use tracing::{error, info, warn};

use wf_audio::{EnergyVad, Frame, Segmenter, WavFileWriter, FRAME_SIZE};
use wf_core::config::Config;
use wf_core::events::{DaemonState, Event};
use wf_post::{Context as PostContext, PostProcessor, Stage};
use wf_stt::{configured_model, SttEngine};
use wf_store::{NewSession, NewStatsSession, SessionOutcome, Store};

use crate::clipboard::ClipboardHandle;
use crate::DaemonResult;

/// Version de ce binaire, écrite telle quelle dans `stats_sessions.app_version`
/// — utile a posteriori pour dater un changement de comportement dans les
/// courbes sans avoir à croiser avec l'historique des commits.
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Dépendances d'une session, résolues à son démarrage. Le moteur (chargé une
/// fois et gardé en RAM) est capturé ici pour toute la durée de la session :
/// s'il est remplacé à chaud entre-temps, la session en cours termine avec
/// celui qu'elle a commencé.
#[derive(Clone)]
pub struct SessionDeps {
    pub engine: Arc<dyn SttEngine>,
    /// Compteurs du moteur ci-dessus : c'est là que le débit constaté
    /// affiché dans les réglages est mesuré.
    pub stats: crate::engine::SharedStats,
    pub post_processor: Arc<dyn PostProcessor>,
    pub clipboard: Option<ClipboardHandle>,
    pub store: Store,
    pub event_tx: broadcast::Sender<Event>,
    pub state: Arc<Mutex<DaemonState>>,
}

/// Métadonnées propres à une session, connues avant que sa transcription ne
/// débute, nécessaires pour l'insérer en historique une fois finalisée.
struct SessionMeta {
    id: String,
    /// Horodatage Unix (secondes) du début de la session.
    created_at: i64,
    /// Pour calculer `duration_ms` à la finalisation.
    started_at: Instant,
    engine_name: String,
    /// Identifiant de modèle seul (sans le backend), pour
    /// `stats_sessions.model` — voir [`NewStatsSession::model`].
    model: Option<String>,
    /// Chemin relatif au répertoire des enregistrements, `None` si la
    /// conservation audio est désactivée.
    audio_rel_path: Option<String>,
    /// Tarif cloud en micro-unités de devise par minute, capturé au
    /// démarrage — comme le moteur lui-même : une dictée se facture au prix
    /// affiché quand elle a commencé, jamais à celui d'un réglage changé
    /// pendant qu'elle courait. `None` pour un moteur local, qui n'est pas
    /// facturé du tout.
    cloud_price_micros_per_min: Option<i64>,
}

/// Accumulateurs remontés du worker de transcription vers la finalisation :
/// tout ce qu'une ligne de `stats_sessions` doit connaître et qu'aucune des
/// deux tâches ne connaît individuellement (segments, temps, échecs).
#[derive(Debug, Default)]
struct SegmentTally {
    /// Somme des durées des segments retenus par le VAD — le dénominateur
    /// honnête du débit (mots/minute), contrairement à la durée de session
    /// qui inclut les silences.
    speech_ms: u64,
    /// Secondes d'audio facturables : chaque segment **transcrit avec
    /// succès** arrondi à la seconde supérieure, puis sommé. Distinct de
    /// `speech_ms` sur deux points, qui sont les deux règles de facturation
    /// retenues :
    /// - l'arrondi est fait segment par segment, parce que chaque segment
    ///   est une requête HTTP distincte, facturée pour elle-même ;
    /// - un segment en échec n'y entre pas : l'API a répondu une erreur,
    ///   elle ne la facture pas.
    ///
    /// Aucun minimum par requête n'est appliqué (certains fournisseurs en
    /// imposent un, ~10 s chez Groq) : le total serait faux pour ceux qui
    /// n'en ont pas, et c'est une estimation, pas une facture.
    billable_s: u64,
    /// Temps de calcul cumulé passé dans le moteur, succès et échecs
    /// confondus : contrairement aux compteurs du moteur, qui n'existent que
    /// pour le facteur temps réel et excluent donc les échecs, ici on veut le
    /// temps réellement dépensé.
    compute_ms: u64,
    segments: u32,
    had_error: bool,
    /// Catégorie du dernier échec de segment rencontré dans la session.
    error_kind: Option<String>,
}

/// Poignée sur une session en cours, permettant de demander son arrêt.
pub struct SessionHandle {
    should_stop: Arc<AtomicBool>,
}

impl SessionHandle {
    pub fn request_stop(&self) {
        self.should_stop.store(true, Ordering::Relaxed);
    }
}

/// Démarre une session : ouvre le flux audio et lance les trois tâches décrites
/// en tête de fichier. Rend la main immédiatement (arrêt et finalisation sont
/// eux aussi non bloquants).
///
/// **Attention** : construire `wf_audio::Capture` (qui contient le
/// `cpal::Stream`) dans une fonction synchrone appelée depuis du code async —
/// même sans jamais faire transiter `Capture` par un paramètre de fonction —
/// provoque une déconnexion immédiate et silencieuse du flux (0 trame reçue,
/// sans que le callback d'erreur cpal ne se déclenche). Reproduit de façon
/// fiable en isolant chaque variante lors du diagnostic ; cause précise non
/// identifiée (probablement une sensibilité de `cpal`/ALSA à l'état du thread
/// appelant). Seule construction fiable trouvée : ouvrir le flux **à
/// l'intérieur du thread dédié lui-même** (un thread OS neuf), et remonter le
/// succès/l'échec via un canal synchrone pour conserver une erreur de démarrage
/// synchrone côté appelant.
pub fn start(config: &Config, deps: SessionDeps) -> DaemonResult<SessionHandle> {
    let should_stop = Arc::new(AtomicBool::new(false));
    let (frame_tx, frame_rx) = mpsc::channel::<Frame>(64);
    let (segment_tx, segment_rx) = mpsc::channel::<Vec<Frame>>(16);

    let session_id = wf_store::new_id();
    let created_at = wf_core::unix_now();
    let audio_rel_path = config
        .storage
        .keep_audio
        .then(|| format!("{session_id}.wav"));
    let audio_full_path = audio_rel_path
        .as_ref()
        .map(|rel_path| deps.store.recordings_dir().join(rel_path));

    let device = config.audio.device.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), wf_audio::AudioError>>();
    let bridge_should_stop = Arc::clone(&should_stop);
    std::thread::spawn(move || {
        let capture = match wf_audio::start_capture(device.as_deref()) {
            Ok(capture) => capture,
            Err(err) => {
                let _ = ready_tx.send(Err(err));
                return;
            }
        };
        let mut wav_writer = match audio_full_path.as_ref().map(WavFileWriter::create) {
            Some(Ok(writer)) => Some(writer),
            Some(Err(err)) => {
                let _ = ready_tx.send(Err(err));
                return;
            }
            None => None,
        };
        tracing::debug!(
            device = %capture.device_name,
            sample_rate = capture.source_sample_rate,
            channels = capture.source_channels,
            "flux de capture ouvert"
        );
        let _ = ready_tx.send(Ok(()));

        let mut received = 0u64;
        loop {
            if bridge_should_stop.load(Ordering::Relaxed) {
                tracing::debug!(received, "arrêt demandé, fin du thread de capture");
                break;
            }
            match capture.frames.recv_timeout(Duration::from_millis(100)) {
                Ok(frame) => {
                    received += 1;
                    if let Some(writer) = wav_writer.as_mut() {
                        if let Err(err) = writer.write_frame(&frame) {
                            warn!(error = %err, "échec de l'écriture du WAV de session");
                        }
                    }
                    if frame_tx.blocking_send(frame).is_err() {
                        tracing::debug!(received, "canal async fermé, fin du thread de capture");
                        break;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    tracing::warn!(received, "flux cpal déconnecté de façon inattendue");
                    break;
                }
            }
        }
        if let Some(writer) = wav_writer {
            if let Err(err) = writer.finalize() {
                warn!(error = %err, "échec de la finalisation du WAV de session");
            }
        }
        // `capture` est droppée ici : le flux cpal se ferme explicitement à la
        // fin de ce thread, jamais avant.
    });

    // Attend la confirmation d'ouverture du flux (résolue en quelques
    // millisecondes) pour pouvoir renvoyer une erreur synchrone si le micro
    // (ou le WAV de session) est indisponible, plutôt que de rendre la main
    // sur une session morte.
    match ready_rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(err)) => return Err(err.into()),
        Err(_) => {
            return Err(crate::DaemonError::TaskJoin(
                "le thread de capture s'est arrêté avant de confirmer l'ouverture du flux"
                    .to_string(),
            ));
        }
    }

    let engine_name = deps.engine.name().to_string();
    let cloud_price_micros_per_min = (!wf_stt::is_local_engine(&engine_name))
        .then(|| config.stt.cloud.price_micros_per_minute());
    let meta = SessionMeta {
        id: session_id,
        created_at,
        started_at: Instant::now(),
        engine_name,
        model: Some(configured_model(&config.stt).to_string()),
        audio_rel_path,
        cloud_price_micros_per_min,
    };

    spawn_segmenting_task(
        config.audio.vad.clone(),
        frame_rx,
        segment_tx,
        deps.event_tx.clone(),
    );
    spawn_transcription_worker(config.language.clone(), segment_rx, deps, meta);

    Ok(SessionHandle { should_stop })
}

fn spawn_segmenting_task(
    vad_config: wf_core::config::VadConfig,
    mut frame_rx: mpsc::Receiver<Frame>,
    segment_tx: mpsc::Sender<Vec<Frame>>,
    event_tx: broadcast::Sender<Event>,
) {
    tokio::spawn(async move {
        tracing::debug!("tâche de segmentation démarrée");
        let mut segmenter = Segmenter::new(EnergyVad::new(), &vad_config);
        let mut received = 0u64;
        while let Some(frame) = frame_rx.recv().await {
            received += 1;
            let _ = event_tx.send(Event::RmsLevel {
                rms: frame_rms(&frame),
            });
            if let Some(segment) = segmenter.push_frame(frame) {
                if segment_tx.send(segment).await.is_err() {
                    break; // le worker de transcription s'est arrêté.
                }
            }
        }
        // Le flux s'arrête ici (fin de session) alors qu'un segment peut
        // être encore ouvert — typiquement un arrêt manuel pendant que
        // l'utilisateur parle encore, avant les `silence_ms` de silence qui
        // referment normalement un segment. Sans ce flush, ces derniers mots
        // seraient perdus silencieusement (jamais transcrits, jamais
        // signalés).
        if let Some(segment) = segmenter.flush() {
            let _ = segment_tx.send(segment).await;
        }
        tracing::debug!(
            received,
            "tâche de segmentation terminée (canal de trames fermé)"
        );
        // `segment_tx` est droppé en sortant de portée : plus de segments à
        // venir, le worker de transcription peut finaliser.
    });
}

fn spawn_transcription_worker(
    language: String,
    mut segment_rx: mpsc::Receiver<Vec<Frame>>,
    deps: SessionDeps,
    meta: SessionMeta,
) {
    tokio::spawn(async move {
        let post_context = PostContext {
            language: language.clone(),
        };
        let mut full_text = String::new();
        let mut tally = SegmentTally::default();

        while let Some(segment_frames) = segment_rx.recv().await {
            let pcm = flatten(&segment_frames);
            let audio_ms = (pcm.len() as u64 * 1000) / wf_audio::SAMPLE_RATE as u64;
            tally.segments += 1;
            tally.speech_ms += audio_ms;

            let transcribe_started = Instant::now();
            let outcome = deps.engine.transcribe(&pcm, &language).await;
            let elapsed_ms = transcribe_started.elapsed().as_millis() as u64;
            tally.compute_ms += elapsed_ms;
            if outcome.is_ok() {
                // Requête aboutie : c'est celle-là, et elle seule, que le
                // fournisseur facture (voir `SegmentTally::billable_s`).
                tally.billable_s += audio_ms.div_ceil(1_000);
                // Alimente le facteur temps réel affiché dans les réglages :
                // la seule mesure honnête de « ce modèle est-il assez rapide
                // sur cette machine ? ». Les échecs sont exclus, leur durée
                // ne dit rien du débit du moteur.
                crate::engine::record_segment(&deps.stats, audio_ms, elapsed_ms);
            }
            match outcome {
                // Segment de silence pur : rien à ajouter.
                Ok(text) if text.is_empty() => {}
                Ok(text) => {
                    let processed = deps
                        .post_processor
                        .process(text, Stage::Segment, &post_context)
                        .await;
                    if !full_text.is_empty() {
                        full_text.push(' ');
                    }
                    full_text.push_str(&processed);
                    let _ = deps
                        .event_tx
                        .send(Event::SegmentTranscribed { text: processed });
                }
                Err(err) => {
                    tally.had_error = true;
                    tally.error_kind = Some(err.kind().to_string());
                    warn!(error = %err, "échec de transcription d'un segment");
                    let _ = deps.event_tx.send(Event::Error {
                        message: err.to_string(),
                    });
                }
            }
        }

        finalize_session(full_text, post_context, deps, meta, tally).await;
    });
}

async fn finalize_session(
    full_text: String,
    post_context: PostContext,
    deps: SessionDeps,
    meta: SessionMeta,
    tally: SegmentTally,
) {
    let SessionDeps {
        post_processor,
        clipboard,
        store,
        event_tx,
        state,
        ..
    } = deps;

    let final_text = post_processor
        .process(full_text, Stage::Final, &post_context)
        .await;

    // Mémoire longue de l'usage (table `stats_sessions`) : écrite dans les
    // **trois** issues d'une session — succès, session vide, échec moteur —
    // contrairement à l'historique ci-dessous, qui n'existe qu'en cas de
    // texte non vide. Sans ça, les métriques de fiabilité ne mesureraient
    // que les succès.
    let (word_count, char_count) = wf_core::counting::count_words(&final_text);
    // En dessous de `MIN_SIGNIFICANT_WORDS`, on traite le résultat comme une
    // session vide : un déclenchement accidentel du raccourci ou une
    // hallucination Whisper produit typiquement un seul mot, jamais une
    // phrase complète (voir le seuil, `wf_core::counting`).
    let is_significant = word_count >= wf_core::counting::MIN_SIGNIFICANT_WORDS;
    let outcome = if is_significant {
        SessionOutcome::Ok
    } else if tally.had_error {
        SessionOutcome::Error
    } else {
        SessionOutcome::Empty
    };
    let stats_record = NewStatsSession {
        session_id: meta.id.clone(),
        created_at: meta.created_at,
        word_count,
        char_count,
        session_ms: meta.started_at.elapsed().as_millis() as i64,
        speech_ms: tally.speech_ms as i64,
        compute_ms: tally.compute_ms as i64,
        segments: tally.segments,
        engine: meta.engine_name.clone(),
        model: meta.model.clone(),
        language: post_context.language.clone(),
        app_version: APP_VERSION.to_string(),
        outcome,
        error_kind: tally.error_kind.clone(),
        cost_micros: cloud_cost_micros(meta.cloud_price_micros_per_min, tally.billable_s),
        price_micros_per_min: meta.cloud_price_micros_per_min,
    };
    if let Err(err) = store.insert_stats_session(stats_record).await {
        error!(error = %err, "échec de l'enregistrement de la session en statistiques");
        let _ = event_tx.send(Event::Error {
            message: err.to_string(),
        });
    }

    if !is_significant {
        // Rien d'assez significatif n'a été transcrit (session vide, moins de
        // deux mots, ou aussitôt annulée) : pas d'entrée d'historique, et on
        // supprime le WAV déjà écrit pour ne laisser aucun fichier orphelin.
        if let Some(rel_path) = &meta.audio_rel_path {
            let full_path = store.recordings_dir().join(rel_path);
            if let Err(err) = tokio::fs::remove_file(&full_path).await {
                if err.kind() != std::io::ErrorKind::NotFound {
                    warn!(error = %err, "échec de la suppression du WAV d'une session vide");
                }
            }
        }
    } else {
        if let Some(clipboard) = &clipboard {
            match clipboard.set_text(final_text.clone()).await {
                Ok(()) => {
                    let _ = event_tx.send(Event::TextCopied);
                }
                Err(err) => {
                    error!(error = %err, "échec de la copie presse-papier");
                    let _ = event_tx.send(Event::Error {
                        message: err.to_string(),
                    });
                }
            }
        }

        let record = NewSession {
            id: meta.id,
            created_at: meta.created_at,
            text: final_text.clone(),
            duration_ms: meta.started_at.elapsed().as_millis() as i64,
            engine: meta.engine_name,
            language: post_context.language.clone(),
            audio_path: meta.audio_rel_path,
        };
        if let Err(err) = store.insert_session(record).await {
            error!(error = %err, "échec de l'enregistrement de la session en historique");
            let _ = event_tx.send(Event::Error {
                message: err.to_string(),
            });
        }
    }

    let _ = event_tx.send(Event::SessionEnded { text: final_text });

    *state.lock().await = DaemonState::Idle;
    // Le retour au repos est le seul changement d'état que le daemon opère
    // de lui-même (les deux autres suivent une requête Start/Stop, qui
    // annonce déjà son résultat). Sans cette diffusion, tout ce qui reflète
    // l'état — icône de zone de notification, barre flottante — resterait
    // figé sur « transcription » jusqu'à la session suivante.
    let _ = event_tx.send(Event::StateChanged {
        state: DaemonState::Idle,
    });
    info!("session terminée");
}

fn flatten(frames: &[Frame]) -> Vec<f32> {
    let mut pcm = Vec::with_capacity(frames.len() * FRAME_SIZE);
    for frame in frames {
        pcm.extend_from_slice(frame);
    }
    pcm
}

fn frame_rms(frame: &Frame) -> f32 {
    let sum_sq: f32 = frame.iter().map(|&s| s * s).sum();
    (sum_sq / frame.len() as f32).sqrt()
}

/// Coût figé d'une session, en micro-unités de devise : les secondes
/// facturables au tarif capturé au démarrage. `0` en local (`price` à
/// `None`), où il n'y a rien à facturer.
///
/// Le calcul est entier de bout en bout — un coût en micro-unités est déjà
/// mille fois plus fin que le centime, et une somme d'entiers reste exacte
/// sur des dizaines de milliers de dictées, ce qu'une somme de `f64` ne
/// garantit pas.
fn cloud_cost_micros(price_micros_per_min: Option<i64>, billable_s: u64) -> i64 {
    let Some(price) = price_micros_per_min else {
        return 0;
    };
    // Arrondi au plus proche plutôt que troncature : sur des milliers de
    // dictées courtes, tronquer sous-estimerait systématiquement le total.
    (price * billable_s as i64 + 30) / 60
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_session_costs_nothing_however_long_it_is() {
        assert_eq!(cloud_cost_micros(None, 3_600), 0);
    }

    /// Le tarif de référence (0,006 €/min, soit 6 000 µ€/min) sur une minute
    /// pleine doit rendre exactement le tarif — c'est le seul point où le
    /// chiffre affiché dans les réglages et celui stocké en base se
    /// vérifient l'un l'autre.
    #[test]
    fn a_full_minute_of_cloud_costs_exactly_one_minute_of_rate() {
        assert_eq!(cloud_cost_micros(Some(6_000), 60), 6_000);
        assert_eq!(cloud_cost_micros(Some(6_000), 30), 3_000);
    }

    #[test]
    fn a_partial_second_rounds_to_the_nearest_micro_unit() {
        // 6 000 µ€/min × 1 s = 100 µ€ pile.
        assert_eq!(cloud_cost_micros(Some(6_000), 1), 100);
        // 100 µ€/min × 1 s = 1,67 µ€ → 2, jamais 1 : tronquer sous-estimerait
        // toujours dans le même sens.
        assert_eq!(cloud_cost_micros(Some(100), 1), 2);
    }

    /// Un moteur cloud dont le tarif a été mis à zéro (fournisseur gratuit,
    /// ou saisie absurde ramenée à 0 par `price_micros_per_minute`) reste
    /// distinct du local : le tarif est *connu*, il vaut zéro.
    #[test]
    fn a_zero_rate_costs_nothing_but_stays_a_known_rate() {
        assert_eq!(cloud_cost_micros(Some(0), 120), 0);
    }
}
