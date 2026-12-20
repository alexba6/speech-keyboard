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
use sha2::{Digest, Sha256};
use tauri::Emitter;
use tokio::io::AsyncWriteExt;

use wf_core::config::{Config, SttBackend};
use wf_core::events::{EngineState, EngineStatus};
use wf_ipc::protocol::Request;
use wf_store::{
    DayDetail, DayPoint, SessionRecord, StatsDetails, StatsOverview, StatsRange, StatsRecords,
    Store,
};

/// Charge la config depuis le disque pour peupler le formulaire de réglages.
///
/// Le fournisseur cloud y est **résolu** au passage : une configuration
/// écrite avant l'existence du catalogue ne nomme aucun fournisseur, et
/// l'interface aurait alors à deviner elle-même lequel des deux champs fait
/// foi. La déduction se fait ici, une fois, avec la règle de
/// `wf_stt::cloud_provider_id` — et le premier enregistrement la fixe dans le
/// TOML. Aucune autre valeur n'est retouchée.
#[tauri::command]
pub fn get_settings() -> Result<Config, String> {
    let mut config = Config::load_or_init().map_err(|err| err.to_string())?;
    config.stt.cloud.provider = Some(wf_stt::cloud_provider_id(&config.stt.cloud).to_string());
    Ok(config)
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
/// le formulaire affiche un simple "clé enregistrée" / "aucune clé". Une clé
/// par fournisseur — voir `wf_core::keyring`.
#[tauri::command]
pub fn api_key_status(provider: String) -> Result<ApiKeyStatusDto, String> {
    wf_core::keyring::get_stt_cloud_api_key(&provider)
        .map(|key| ApiKeyStatusDto {
            is_set: key.is_some(),
        })
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub fn set_api_key(provider: String, key: String) -> Result<(), String> {
    wf_core::keyring::set_stt_cloud_api_key(&provider, &key).map_err(|err| err.to_string())
}

/// Un modèle proposé par un fournisseur cloud, avec son tarif public.
#[derive(Serialize)]
pub struct ProviderModelDto {
    id: String,
    label: String,
    note: String,
    price_per_minute: f64,
}

/// Un fournisseur du catalogue `wf_stt::providers`, croisé avec la présence
/// d'une clé pour lui dans le trousseau — l'interface a besoin des deux en
/// même temps, et un seul aller-retour suffit.
#[derive(Serialize)]
pub struct ProviderDto {
    id: String,
    label: String,
    note: String,
    base_url: String,
    editable_base_url: bool,
    needs_api_key: bool,
    console_url: Option<String>,
    models: Vec<ProviderModelDto>,
    /// Une clé est enregistrée pour ce fournisseur. Jamais la clé elle-même.
    has_api_key: bool,
}

/// Le catalogue des fournisseurs cloud. Le mode « personnalisé » n'y figure
/// pas : il se définit par l'absence d'entrée (`wf_stt::providers::CUSTOM_ID`),
/// et c'est l'interface qui en propose la carte.
#[tauri::command]
pub fn list_providers() -> Result<Vec<ProviderDto>, String> {
    wf_stt::providers::PROVIDERS
        .iter()
        .map(|provider| {
            let has_api_key = wf_core::keyring::get_stt_cloud_api_key(provider.id)
                .map_err(|err| err.to_string())?
                .is_some();
            Ok(ProviderDto {
                id: provider.id.to_string(),
                label: provider.label.to_string(),
                note: provider.note.to_string(),
                base_url: provider.base_url.to_string(),
                editable_base_url: provider.editable_base_url,
                needs_api_key: provider.needs_api_key,
                console_url: provider.console_url.map(str::to_string),
                models: provider
                    .models
                    .iter()
                    .map(|model| ProviderModelDto {
                        id: model.id.to_string(),
                        label: model.label.to_string(),
                        note: model.note.to_string(),
                        price_per_minute: model.price_per_minute,
                    })
                    .collect(),
                has_api_key,
            })
        })
        .collect()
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
    let mut hasher = Sha256::new();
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
                hasher.update(&chunk);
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

    let result = match result {
        Ok(true) => verify_checksum(model, &hasher.finalize()).map(|()| true),
        other => other,
    };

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

/// Compare l'empreinte du fichier reçu à celle du catalogue. Un modèle est lu
/// par du code natif (whisper.cpp) : un fichier altéré ou tronqué ne doit
/// jamais y arriver. Un modèle hors catalogue n'a pas d'empreinte connue, il
/// est accepté avec un avertissement.
fn verify_checksum(model: &str, digest: &[u8]) -> Result<(), String> {
    let Some(info) = wf_stt::models::find(model) else {
        tracing::warn!(model, "modèle hors catalogue : intégrité non vérifiée");
        return Ok(());
    };
    let actual: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    if actual == info.sha256 {
        Ok(())
    } else {
        Err(format!(
            "empreinte SHA-256 inattendue pour « {model} » : fichier supprimé, réessayez"
        ))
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
    fn a_model_that_does_not_match_its_checksum_is_rejected() {
        assert!(verify_checksum("tiny-q5_1", &Sha256::digest(b"autre fichier")).is_err());
        // Hors catalogue : pas d'empreinte connue, accepté avec avertissement.
        assert!(verify_checksum("tiny.en", &Sha256::digest(b"autre fichier")).is_ok());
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

/// Audio d'une session, encodé en base64. Le frontend désigne une session et
/// jamais un chemin : il ne peut lire aucun autre fichier.
#[tauri::command]
pub async fn read_audio(store: tauri::State<'_, Store>, id: String) -> Result<String, String> {
    store
        .read_session_audio(&id)
        .await
        .map_err(|err| err.to_string())?
        .map(|bytes| STANDARD.encode(bytes))
        .ok_or_else(|| "aucun audio pour cette dictée".to_string())
}

// ---------- Métriques (mémoire longue de l'usage, table `stats_sessions`) ----------

#[derive(Serialize)]
pub struct StatsOverviewDto {
    words_total: i64,
    words_previous_period: Option<i64>,
    sessions_total: i64,
    speech_ms_total: i64,
    current_streak_days: i64,
    longest_streak_days: i64,
}

impl From<StatsOverview> for StatsOverviewDto {
    fn from(overview: StatsOverview) -> Self {
        Self {
            words_total: overview.words_total,
            words_previous_period: overview.words_previous_period,
            sessions_total: overview.sessions_total,
            speech_ms_total: overview.speech_ms_total,
            current_streak_days: overview.current_streak_days,
            longest_streak_days: overview.longest_streak_days,
        }
    }
}

/// Les quatre chiffres de tête sur `range` (`"7d"`, `"30d"`, `"12m"` ou
/// `"all"`).
#[tauri::command]
pub async fn stats_overview(
    store: tauri::State<'_, Store>,
    range: String,
) -> Result<StatsOverviewDto, String> {
    let range =
        StatsRange::parse(&range).ok_or_else(|| format!("période inconnue : « {range} »"))?;
    store
        .stats_overview(range, wf_core::unix_now())
        .await
        .map(Into::into)
        .map_err(|err| err.to_string())
}

#[derive(Serialize)]
pub struct DayPointDto {
    date: String,
    count: i64,
    words: i64,
    speech_ms: i64,
}

impl From<DayPoint> for DayPointDto {
    fn from(point: DayPoint) -> Self {
        Self {
            date: point.date,
            count: point.count,
            words: point.words,
            speech_ms: point.speech_ms,
        }
    }
}

/// Calendrier d'activité entre `from` et `to` inclus (`"AAAA-MM-JJ"`) : un
/// point par jour actif, jamais un pour chaque jour de la période.
#[tauri::command]
pub async fn stats_calendar(
    store: tauri::State<'_, Store>,
    from: String,
    to: String,
) -> Result<Vec<DayPointDto>, String> {
    store
        .stats_calendar(from, to)
        .await
        .map(|points| points.into_iter().map(Into::into).collect())
        .map_err(|err| err.to_string())
}

#[derive(Serialize)]
pub struct DayDetailDto {
    date: String,
    count: i64,
    words: i64,
    speech_ms: i64,
    first_created_at: i64,
    last_created_at: i64,
    cost_micros: i64,
    still_in_history: i64,
}

impl From<DayDetail> for DayDetailDto {
    fn from(detail: DayDetail) -> Self {
        Self {
            date: detail.date,
            count: detail.count,
            words: detail.words,
            speech_ms: detail.speech_ms,
            first_created_at: detail.first_created_at,
            last_created_at: detail.last_created_at,
            cost_micros: detail.cost_micros,
            still_in_history: detail.still_in_history,
        }
    }
}

/// Détail d'un jour (`"AAAA-MM-JJ"`) pour le tiroir du calendrier. `null` si
/// aucune dictée n'a abouti ce jour-là.
#[tauri::command]
pub async fn stats_day(
    store: tauri::State<'_, Store>,
    date: String,
) -> Result<Option<DayDetailDto>, String> {
    store
        .stats_day(date)
        .await
        .map(|detail| detail.map(Into::into))
        .map_err(|err| err.to_string())
}

/// Réinitialisation explicite des statistiques — zone dangereuse distincte
/// d'« Effacer l'historique » : les deux tables ne se suivent jamais l'une
/// l'autre (voir `wf_store::Store::reset_stats`).
#[tauri::command]
pub async fn reset_stats(store: tauri::State<'_, Store>) -> Result<(), String> {
    store.reset_stats().await.map_err(|err| err.to_string())
}

/// Export CSV complet de `stats_sessions`, pour l'utilisateur qui veut ses
/// propres chiffres hors de l'application.
#[tauri::command]
pub async fn export_stats(store: tauri::State<'_, Store>) -> Result<String, String> {
    store
        .export_stats_csv()
        .await
        .map_err(|err| err.to_string())
}

#[derive(Serialize)]
pub struct DurationBucketsDto {
    under_10s: i64,
    s10_30: i64,
    s30_2m: i64,
    over_2m: i64,
}

#[derive(Serialize)]
pub struct ReliabilityBreakdownDto {
    ok: i64,
    empty: i64,
    error: i64,
}

#[derive(Serialize)]
pub struct EngineBreakdownDto {
    local_words: i64,
    local_sessions: i64,
    cloud_words: i64,
    cloud_sessions: i64,
    cloud_cost_micros: i64,
    cloud_unpriced_sessions: i64,
}

#[derive(Serialize)]
pub struct ModelPerformanceDto {
    model: String,
    speech_ms: i64,
    compute_ms: i64,
}

#[derive(Serialize)]
pub struct StatsDetailsDto {
    hourly_words: [i64; 24],
    weekday_words: [i64; 7],
    duration_buckets: DurationBucketsDto,
    reliability: ReliabilityBreakdownDto,
    engine_breakdown: EngineBreakdownDto,
    model_performance: Vec<ModelPerformanceDto>,
}

impl From<StatsDetails> for StatsDetailsDto {
    fn from(details: StatsDetails) -> Self {
        Self {
            hourly_words: details.hourly_words,
            weekday_words: details.weekday_words,
            duration_buckets: DurationBucketsDto {
                under_10s: details.duration_buckets.under_10s,
                s10_30: details.duration_buckets.s10_30,
                s30_2m: details.duration_buckets.s30_2m,
                over_2m: details.duration_buckets.over_2m,
            },
            reliability: ReliabilityBreakdownDto {
                ok: details.reliability.ok,
                empty: details.reliability.empty,
                error: details.reliability.error,
            },
            engine_breakdown: EngineBreakdownDto {
                local_words: details.engine_breakdown.local_words,
                local_sessions: details.engine_breakdown.local_sessions,
                cloud_words: details.engine_breakdown.cloud_words,
                cloud_sessions: details.engine_breakdown.cloud_sessions,
                cloud_cost_micros: details.engine_breakdown.cloud_cost_micros,
                cloud_unpriced_sessions: details.engine_breakdown.cloud_unpriced_sessions,
            },
            model_performance: details
                .model_performance
                .into_iter()
                .map(|entry| ModelPerformanceDto {
                    model: entry.model,
                    speech_ms: entry.speech_ms,
                    compute_ms: entry.compute_ms,
                })
                .collect(),
        }
    }
}

/// Le reste du catalogue de métriques (rythme, fiabilité, moteurs) sur
/// `range` — voir `wf_store::Store::stats_details`.
#[tauri::command]
pub async fn stats_details(
    store: tauri::State<'_, Store>,
    range: String,
) -> Result<StatsDetailsDto, String> {
    let range =
        StatsRange::parse(&range).ok_or_else(|| format!("période inconnue : « {range} »"))?;
    store
        .stats_details(range, wf_core::unix_now())
        .await
        .map(Into::into)
        .map_err(|err| err.to_string())
}

#[derive(Serialize)]
pub struct StatsRecordsDto {
    total_words: i64,
    longest_dictation_words: i64,
    longest_dictation_ms: i64,
    total_cost_micros: i64,
    unpriced_cloud_sessions: i64,
}

impl From<StatsRecords> for StatsRecordsDto {
    fn from(records: StatsRecords) -> Self {
        Self {
            total_words: records.total_words,
            longest_dictation_words: records.longest_dictation_words,
            longest_dictation_ms: records.longest_dictation_ms,
            total_cost_micros: records.total_cost_micros,
            unpriced_cloud_sessions: records.unpriced_cloud_sessions,
        }
    }
}

/// Records absolus, jamais bornés à une période — voir
/// `wf_store::Store::stats_records`.
#[tauri::command]
pub async fn stats_records(store: tauri::State<'_, Store>) -> Result<StatsRecordsDto, String> {
    store
        .stats_records()
        .await
        .map(Into::into)
        .map_err(|err| err.to_string())
}
