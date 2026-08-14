//! Commandes Tauri pour la fenêtre de réglages et d'historique.
//!
//! `get_settings`/`save_settings` font transiter la [`wf_core::config::Config`]
//! **entière**, sans DTO intermédiaire : elle dérive déjà `Serialize` et
//! `Deserialize` avec des noms de champs directement exploitables, et
//! `#[serde(deny_unknown_fields)]` impose de toute façon à `save_settings` de
//! recevoir la forme exacte reçue de `get_settings` (aller-retour complet
//! plutôt que mise à jour partielle : les sections non exposées dans le
//! formulaire, ex. `audio.vad`, ne sont jamais perdues). La clé API cloud n'y
//! figure jamais : commandes dédiées vers le trousseau de l'OS.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::StreamExt;
use serde::Serialize;
use tauri::Emitter;
use tokio::io::AsyncWriteExt;

use wf_core::config::{Config, SttBackend};
use wf_core::events::{EngineState, EngineStatus};
use wf_ipc::protocol::Request;
use wf_store::{SessionRecord, Store};

/// Charge la config depuis le disque pour peupler le formulaire de réglages.
#[tauri::command]
pub fn get_settings() -> Result<Config, String> {
    Config::load_or_init().map_err(|err| err.to_string())
}

/// Écrit la config sur disque puis l'applique à chaud, à trois endroits qui
/// en dépendent :
///
/// 1. le daemon embarqué, via la même commande IPC que celle exposée à `wf-cli`
///    (`reload-config`) — appelée ici directement en process, sans passer par
///    le socket Unix. C'est lui qui recharge le moteur de transcription si
///    `stt` a changé ;
/// 2. la fenêtre de la barre flottante, dont la position, la taille et la
///    visibilité sont des propriétés natives, pas du CSS ;
/// 3. les fenêtres elles-mêmes, par un événement `config-changed`, pour ce
///    que leur frontend a lu au montage (côté d'ancrage, bip).
///
/// Sans ces trois-là, « enregistré » s'affichait alors que rien n'avait
/// changé dans l'application avant son redémarrage.
#[tauri::command]
pub async fn save_settings(
    app: tauri::AppHandle,
    config: Config,
    daemon: tauri::State<'_, wf_daemon::Daemon>,
) -> Result<(), String> {
    let path = wf_core::paths::config_file().map_err(|err| err.to_string())?;
    config.save(&path).map_err(|err| err.to_string())?;
    daemon.handle_request(Request::ReloadConfig).await;

    // GTK n'est pas thread-safe et cette commande tourne sur l'exécuteur
    // tokio : la manipulation de fenêtre repasse par le thread principal.
    let ui = config.ui.clone();
    let app_handle = app.clone();
    app.run_on_main_thread(move || {
        if let Err(err) = crate::overlay::apply_ui_config(&app_handle, &ui) {
            tracing::warn!(error = %err, "impossible d'appliquer les réglages à la barre flottante");
        }
    })
    .map_err(|err| err.to_string())?;

    let _ = app.emit("config-changed", ());
    Ok(())
}

#[derive(Serialize)]
pub struct InputDeviceDto {
    name: String,
    is_default: bool,
}

/// Périphériques d'entrée disponibles, pour la liste déroulante des
/// réglages audio.
#[tauri::command]
pub fn list_input_devices() -> Result<Vec<InputDeviceDto>, String> {
    wf_audio::list_input_devices()
        .map(|devices| {
            devices
                .into_iter()
                .map(|device| InputDeviceDto {
                    name: device.name,
                    is_default: device.is_default,
                })
                .collect()
        })
        .map_err(|err| err.to_string())
}

#[derive(Serialize)]
pub struct ApiKeyStatusDto {
    is_set: bool,
}

/// Ne renvoie jamais la clé elle-même, seulement si une clé est enregistrée :
/// le formulaire affiche un simple "clé enregistrée" / "aucune clé".
#[tauri::command]
pub fn api_key_status() -> Result<ApiKeyStatusDto, String> {
    wf_core::keyring::get_stt_cloud_api_key()
        .map(|key| ApiKeyStatusDto {
            is_set: key.is_some(),
        })
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub fn set_api_key(key: String) -> Result<(), String> {
    wf_core::keyring::set_stt_cloud_api_key(&key).map_err(|err| err.to_string())
}

/// Un modèle local tel que présenté dans les réglages : ses caractéristiques
/// (catalogue `wf_stt::models`) et son état sur cette machine.
#[derive(Serialize)]
pub struct ModelDto {
    id: String,
    label: String,
    note: String,
    /// Vitesse et qualité relatives, de 1 à 5. `None` pour un modèle hors
    /// catalogue (identifiant écrit à la main dans la configuration).
    speed: Option<u8>,
    accuracy: Option<u8>,
    quantized: Option<bool>,
    /// Taille du fichier sur le disque, ou estimation du téléchargement à
    /// venir s'il n'y est pas encore.
    size_bytes: Option<u64>,
    downloaded: bool,
    /// Modèle désigné par `stt.local.model`, qu'il soit chargé ou non.
    selected: bool,
    /// Modèle réellement chargé en mémoire à cet instant.
    loaded: bool,
}

#[derive(Serialize)]
pub struct ModelsDto {
    /// Répertoire des modèles, affiché tel quel dans les réglages.
    directory: String,
    /// Somme des tailles des modèles téléchargés.
    disk_bytes: u64,
    models: Vec<ModelDto>,
}

/// Catalogue des modèles locaux croisé avec l'état du disque et le moteur
/// réellement chargé.
///
/// Le catalogue n'est pas une liste blanche : un `stt.local.model` inconnu
/// (édité à la main, publié en amont après cette version) est ajouté à la
/// liste sans métadonnées plutôt que d'être escamoté — l'utilisateur doit
/// voir le modèle que sa configuration désigne.
#[tauri::command]
pub async fn list_models(daemon: tauri::State<'_, wf_daemon::Daemon>) -> Result<ModelsDto, String> {
    let config = Config::load_or_init().map_err(|err| err.to_string())?;
    let selected = config.stt.local.model;
    let status = daemon.engine_report().await.status;
    let loaded = (status.backend == SttBackend::Local && status.state == EngineState::Ready)
        .then_some(status.model);

    let directory = wf_core::paths::models_dir().map_err(|err| err.to_string())?;

    let mut ids: Vec<String> = wf_stt::models::CATALOG
        .iter()
        .map(|model| model.id.to_string())
        .collect();
    for extra in [Some(&selected), loaded.as_ref()].into_iter().flatten() {
        if !ids.contains(extra) {
            ids.push(extra.clone());
        }
    }

    let mut disk_bytes = 0;
    let mut models = Vec::with_capacity(ids.len());
    for id in ids {
        let info = wf_stt::models::find(&id);
        let on_disk = file_size(&directory.join(wf_stt::models::file_name(&id))).await;
        if let Some(bytes) = on_disk {
            disk_bytes += bytes;
        }
        models.push(ModelDto {
            label: info.map_or_else(|| id.clone(), |info| info.label.to_string()),
            note: info
                .map(|info| info.note.to_string())
                .unwrap_or_else(|| "Modèle hors catalogue, configuré à la main.".to_string()),
            speed: info.map(|info| info.speed),
            accuracy: info.map(|info| info.accuracy),
            quantized: info.map(|info| info.quantized),
            size_bytes: on_disk.or_else(|| info.map(|info| info.download_bytes)),
            downloaded: on_disk.is_some(),
            selected: id == selected,
            loaded: loaded.as_deref() == Some(id.as_str()),
            id,
        });
    }

    Ok(ModelsDto {
        directory: directory.display().to_string(),
        disk_bytes,
        models,
    })
}

#[derive(Serialize)]
pub struct EngineStatusDto {
    /// `loading` | `ready` | `failed`, l'état du moteur réellement chargé.
    state: &'static str,
    backend: SttBackend,
    model: String,
    engine: String,
    load_ms: Option<u64>,
    message: Option<String>,
    /// Le modèle chargé n'est pas celui que désigne la configuration : un
    /// chargement est en cours, ou le dernier a échoué.
    stale: bool,
    /// Taille du fichier du modèle chargé — première approximation de ce
    /// qu'il occupe en mémoire.
    model_bytes: Option<u64>,
    /// Empreinte mémoire résidente du processus entier (Linux seulement) :
    /// l'application, sa webview et le modèle chargé.
    process_rss_bytes: Option<u64>,
    /// Segments transcrits depuis le chargement du moteur.
    segments: u64,
    /// Secondes d'audio traitées par seconde de calcul : au-dessus de 1, le
    /// moteur transcrit plus vite que la parole. `None` avant le premier
    /// segment.
    realtime_factor: Option<f64>,
}

/// Ce que le daemon a réellement en mémoire, et ce que ça donne — par
/// opposition à ce que dit la configuration.
#[tauri::command]
pub async fn engine_status(
    daemon: tauri::State<'_, wf_daemon::Daemon>,
) -> Result<EngineStatusDto, String> {
    let report = daemon.engine_report().await;
    let status = report.status;
    let config = Config::load_or_init().map_err(|err| err.to_string())?;

    let model_bytes = if status.backend == SttBackend::Local {
        match wf_stt::models::model_path(&status.model) {
            Ok(path) => file_size(&path).await,
            Err(_) => None,
        }
    } else {
        None
    };

    Ok(EngineStatusDto {
        state: match status.state {
            EngineState::Loading => "loading",
            EngineState::Ready => "ready",
            EngineState::Failed => "failed",
        },
        stale: is_stale(&status, &config),
        backend: status.backend,
        model: status.model,
        engine: status.engine,
        load_ms: status.load_ms,
        message: status.message,
        model_bytes,
        process_rss_bytes: process_rss_bytes(),
        segments: report.stats.segments,
        realtime_factor: report.stats.realtime_factor(),
    })
}

/// Le moteur chargé correspond-il encore à la configuration ? Faux pendant un
/// chargement (normal, transitoire) et après un échec (le moteur précédent —
/// ou aucun — reste en place).
fn is_stale(status: &EngineStatus, config: &Config) -> bool {
    status.state != EngineState::Ready
        || status.backend != config.stt.backend
        || status.model != wf_stt::configured_model(&config.stt)
}

/// Recharge le moteur depuis la configuration courante : le « réessayer »
/// après un échec, sans avoir à modifier un réglage pour le déclencher.
#[tauri::command]
pub async fn reload_engine(daemon: tauri::State<'_, wf_daemon::Daemon>) -> Result<(), String> {
    daemon.reload_engine().await;
    Ok(())
}

/// Téléchargements en cours, pour pouvoir les annuler : un modèle pèse
/// jusqu'à 1,6 Go, un clic par erreur ne doit pas condamner à attendre.
#[derive(Default)]
pub struct Downloads {
    cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl Downloads {
    fn start(&self, model: &str) -> Result<Arc<AtomicBool>, String> {
        let mut cancels = self.lock();
        if cancels.contains_key(model) {
            return Err(format!("téléchargement de {model} déjà en cours"));
        }
        let flag = Arc::new(AtomicBool::new(false));
        cancels.insert(model.to_string(), Arc::clone(&flag));
        Ok(flag)
    }

    fn finish(&self, model: &str) {
        self.lock().remove(model);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<AtomicBool>>> {
        self.cancels
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[tauri::command]
pub fn cancel_model_download(
    downloads: tauri::State<'_, Downloads>,
    model: String,
) -> Result<(), String> {
    match downloads.lock().get(&model) {
        Some(flag) => {
            flag.store(true, Ordering::Relaxed);
            Ok(())
        }
        None => Err(format!("aucun téléchargement en cours pour {model}")),
    }
}

#[derive(Clone, Serialize)]
struct DownloadProgress {
    model: String,
    received_bytes: u64,
    /// `Content-Length` de la réponse ; absent si le serveur ne l'annonce pas
    /// (l'interface affiche alors les octets reçus sans pourcentage).
    total_bytes: Option<u64>,
}

/// Intervalle entre deux événements de progression. Un événement par bloc
/// reçu saturerait la webview (des milliers par seconde sur une connexion
/// rapide) sans rien apporter à l'œil.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(150);

/// Télécharge un modèle ggml depuis le dépôt HuggingFace officiel de
/// whisper.cpp (même source que `just fetch-model`), en flux, avec
/// progression et annulation.
///
/// Rend `true` si le fichier est arrivé complet, `false` s'il a été annulé —
/// une annulation demandée par l'utilisateur n'est pas une erreur.
///
/// Le flux est écrit au fur et à mesure plutôt que chargé en mémoire : à
/// 1,6 Go pour `large-v3-turbo`, la réponse entière en RAM était une pointe
/// mémoire inutile, et surtout impossible à afficher (aucune progression
/// n'existe avant que tout ne soit reçu).
#[tauri::command]
pub async fn download_model(
    app: tauri::AppHandle,
    downloads: tauri::State<'_, Downloads>,
    daemon: tauri::State<'_, wf_daemon::Daemon>,
    model: String,
) -> Result<bool, String> {
    let dest = wf_stt::models::model_path(&model).map_err(|err| err.to_string())?;
    let url = wf_stt::models::download_url(&model).map_err(|err| err.to_string())?;
    let cancelled = downloads.start(&model)?;

    let outcome = stream_to_file(&app, &url, &dest, &model, &cancelled).await;
    downloads.finish(&model);

    // Un modèle attendu par la configuration mais absent laisse le moteur en
    // échec : maintenant qu'il est là, on charge sans attendre une action de
    // plus (le reste du temps, c'est le changement de configuration qui
    // déclenche le chargement).
    if matches!(outcome, Ok(true)) {
        let config = Config::load_or_init().map_err(|err| err.to_string())?;
        let status = daemon.engine_report().await.status;
        if config.stt.backend == SttBackend::Local
            && config.stt.local.model == model
            && status.state != EngineState::Ready
        {
            daemon.reload_engine().await;
        }
    }

    outcome
}

async fn stream_to_file(
    app: &tauri::AppHandle,
    url: &str,
    dest: &Path,
    model: &str,
    cancelled: &AtomicBool,
) -> Result<bool, String> {
    let models_dir = dest
        .parent()
        .ok_or_else(|| "chemin de modèle invalide".to_string())?;
    tokio::fs::create_dir_all(models_dir)
        .await
        .map_err(|err| err.to_string())?;

    let response = reqwest::get(url).await.map_err(|err| err.to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "téléchargement échoué : HTTP {} — le modèle « {model} » existe-t-il en amont ?",
            response.status()
        ));
    }
    let total_bytes = response.content_length();

    // Écrit sous un nom temporaire puis renomme : ni une erreur réseau, ni
    // une annulation, ni une coupure de courant ne doivent laisser un `.bin`
    // tronqué que `list_models` rapporterait ensuite comme téléchargé.
    let tmp_dest = dest.with_extension("bin.part");
    let mut file = tokio::fs::File::create(&tmp_dest)
        .await
        .map_err(|err| err.to_string())?;

    let mut stream = response.bytes_stream();
    let mut received_bytes = 0u64;
    let mut last_progress = Instant::now() - PROGRESS_INTERVAL;
    let emit = |received_bytes| {
        let _ = app.emit(
            "model-download",
            DownloadProgress {
                model: model.to_string(),
                received_bytes,
                total_bytes,
            },
        );
    };

    let result = loop {
        if cancelled.load(Ordering::Relaxed) {
            break Ok(false);
        }
        match stream.next().await {
            Some(Ok(chunk)) => {
                if let Err(err) = file.write_all(&chunk).await {
                    break Err(err.to_string());
                }
                received_bytes += chunk.len() as u64;
                if last_progress.elapsed() >= PROGRESS_INTERVAL {
                    last_progress = Instant::now();
                    emit(received_bytes);
                }
            }
            Some(Err(err)) => break Err(err.to_string()),
            None => break Ok(true),
        }
    };

    // Ferme le fichier avant de le renommer ou de le supprimer, sans quoi
    // les données encore en tampon seraient écrites après le renommage.
    if let Err(err) = file.shutdown().await {
        tracing::warn!(error = %err, "fermeture du fichier de modèle partiel");
    }
    drop(file);

    match result {
        Ok(true) => {
            tokio::fs::rename(&tmp_dest, dest)
                .await
                .map_err(|err| err.to_string())?;
            emit(received_bytes);
            tracing::info!(model, received_bytes, "modèle téléchargé");
            Ok(true)
        }
        outcome => {
            let _ = tokio::fs::remove_file(&tmp_dest).await;
            outcome
        }
    }
}

/// Supprime le fichier d'un modèle pour récupérer l'espace disque. Refuse le
/// modèle que la configuration désigne : le supprimer laisserait
/// l'application sans moteur au prochain démarrage, sans que rien ne l'ait
/// annoncé.
#[tauri::command]
pub async fn delete_model(model: String) -> Result<(), String> {
    let config = Config::load_or_init().map_err(|err| err.to_string())?;
    if config.stt.local.model == model {
        return Err(format!(
            "« {model} » est le modèle sélectionné : choisissez-en un autre avant de le supprimer"
        ));
    }
    let path = wf_stt::models::model_path(&model).map_err(|err| err.to_string())?;
    tokio::fs::remove_file(&path)
        .await
        .map_err(|err| err.to_string())?;
    tracing::info!(model, "modèle supprimé");
    Ok(())
}

/// Taille d'un fichier, `None` s'il n'existe pas.
async fn file_size(path: &PathBuf) -> Option<u64> {
    tokio::fs::metadata(path)
        .await
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len())
}

/// Mémoire résidente du processus, lue dans `/proc/self/statm` (deuxième
/// champ : pages résidentes). Le daemon partageant le process de l'application,
/// c'est bien le coût du modèle chargé qui domine cette valeur — c'est une
/// mesure du tout, pas du modèle seul.
#[cfg(target_os = "linux")]
fn process_rss_bytes() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // `sysconf(_SC_PAGESIZE)` vaut 4 Kio sur toutes les architectures visées
    // ici ; le lire demanderait une dépendance à libc pour un facteur connu.
    Some(resident_pages * 4096)
}

#[cfg(not(target_os = "linux"))]
fn process_rss_bytes() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(backend: SttBackend, model: &str) -> EngineStatus {
        EngineStatus {
            state: EngineState::Ready,
            backend,
            model: model.to_string(),
            engine: model.to_string(),
            load_ms: Some(1),
            message: None,
        }
    }

    #[test]
    fn an_engine_built_from_the_current_config_is_not_stale() {
        let config = Config::default();
        let status = ready(SttBackend::Local, &config.stt.local.model);
        assert!(!is_stale(&status, &config));
    }

    #[test]
    fn a_model_changed_in_the_config_marks_the_loaded_engine_stale() {
        // Le cas qui n'était pas détectable avant : la config demande un
        // modèle, le daemon en a un autre en mémoire.
        let mut config = Config::default();
        let status = ready(SttBackend::Local, &config.stt.local.model);
        config.stt.local.model = "small-q5_1".to_string();
        assert!(is_stale(&status, &config));
    }

    #[test]
    fn switching_backend_marks_the_loaded_engine_stale() {
        let mut config = Config::default();
        let status = ready(SttBackend::Local, &config.stt.local.model);
        config.stt.backend = SttBackend::Cloud;
        assert!(is_stale(&status, &config));
    }

    #[test]
    fn a_loading_or_failed_engine_is_always_stale() {
        let config = Config::default();
        for state in [EngineState::Loading, EngineState::Failed] {
            let status = EngineStatus {
                state,
                ..ready(SttBackend::Local, &config.stt.local.model)
            };
            assert!(is_stale(&status, &config), "état {state:?}");
        }
    }
}

/// Installe directement le raccourci GNOME (contrairement à
/// `wf-cli install-shortcut`, qui se contente de l'afficher) : ce bouton
/// des réglages est lui-même le geste de confirmation explicite de
/// l'utilisateur.
#[tauri::command]
pub fn install_gnome_shortcut() -> Result<(), String> {
    let plan = wf_core::shortcut::plan(wf_core::shortcut::DEFAULT_ACCELERATOR);
    wf_core::shortcut::install(&plan)
}

#[derive(Serialize)]
pub struct SessionRecordDto {
    id: String,
    created_at: i64,
    text: String,
    duration_ms: i64,
    engine: String,
    language: String,
    audio_path: Option<String>,
}

impl From<SessionRecord> for SessionRecordDto {
    fn from(record: SessionRecord) -> Self {
        Self {
            id: record.id,
            created_at: record.created_at,
            text: record.text,
            duration_ms: record.duration_ms,
            engine: record.engine,
            language: record.language,
            audio_path: record.audio_path,
        }
    }
}

/// Liste antéchronologique paginée (pas de recherche, pas d'édition).
#[tauri::command]
pub async fn list_history(
    store: tauri::State<'_, Store>,
    limit: u32,
    offset: u32,
) -> Result<Vec<SessionRecordDto>, String> {
    store
        .list_sessions(limit, offset)
        .await
        .map(|records| records.into_iter().map(Into::into).collect())
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn delete_history_entry(store: tauri::State<'_, Store>, id: String) -> Result<(), String> {
    store.delete_session(&id).await.map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn clear_history(store: tauri::State<'_, Store>) -> Result<(), String> {
    store.clear_all().await.map_err(|err| err.to_string())
}

/// Contenu WAV encodé en base64, pour un `<audio src="data:...">` côté
/// frontend — évite d'avoir à exposer le répertoire des enregistrements via
/// le protocole d'assets Tauri et sa configuration de portée.
#[tauri::command]
pub async fn read_audio(store: tauri::State<'_, Store>, audio_path: String) -> Result<String, String> {
    let full_path = store.recordings_dir().join(&audio_path);
    let bytes = tokio::fs::read(&full_path)
        .await
        .map_err(|err| err.to_string())?;
    Ok(STANDARD.encode(bytes))
}
