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

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;

use wf_core::config::Config;
use wf_ipc::protocol::Request;
use wf_store::{SessionRecord, Store};

/// Charge la config depuis le disque pour peupler le formulaire de réglages.
#[tauri::command]
pub fn get_settings() -> Result<Config, String> {
    Config::load_or_init().map_err(|err| err.to_string())
}

/// Écrit la config sur disque puis déclenche un rechargement à chaud du daemon
/// embarqué via la même commande IPC que celle exposée à `wf-cli`
/// (`reload-config`) — appelée ici directement en process, sans passer par le
/// socket Unix.
#[tauri::command]
pub async fn save_settings(
    config: Config,
    daemon: tauri::State<'_, wf_daemon::Daemon>,
) -> Result<(), String> {
    let path = wf_core::paths::config_file().map_err(|err| err.to_string())?;
    config.save(&path).map_err(|err| err.to_string())?;
    daemon.handle_request(Request::ReloadConfig).await;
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

#[derive(Serialize)]
pub struct ModelStatusDto {
    downloaded: bool,
}

/// Identifiant de modèle (ex. `large-v3-turbo-q5_0`) → présence du fichier
/// `ggml-<model>.bin` dans le répertoire des modèles.
#[tauri::command]
pub fn model_status(model: String) -> Result<ModelStatusDto, String> {
    let path = model_file_path(&model)?;
    Ok(ModelStatusDto {
        downloaded: path.exists(),
    })
}

/// Télécharge un modèle ggml depuis le dépôt HuggingFace officiel de
/// whisper.cpp (même source que `just fetch-model`). Charge la réponse
/// entière en mémoire avant écriture plutôt que de streamer : les modèles
/// de ce projet (quelques centaines de Mo) tiennent largement en RAM, et
/// l'opération est rare et déclenchée explicitement par l'utilisateur — pas
/// un chemin chaud qui justifierait la complexité d'un flux progressif.
#[tauri::command]
pub async fn download_model(model: String) -> Result<(), String> {
    let dest = model_file_path(&model)?;
    let models_dir = dest
        .parent()
        .ok_or_else(|| "chemin de modèle invalide".to_string())?;
    tokio::fs::create_dir_all(models_dir)
        .await
        .map_err(|err| err.to_string())?;

    let url = format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-{model}.bin");
    let response = reqwest::get(&url).await.map_err(|err| err.to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "téléchargement échoué : HTTP {}",
            response.status()
        ));
    }
    let bytes = response.bytes().await.map_err(|err| err.to_string())?;

    // Écrit sous un nom temporaire puis renomme : un échec en cours
    // d'écriture ne doit jamais laisser un fichier `.bin` tronqué que
    // `model_status` rapporterait ensuite comme "téléchargé".
    let tmp_dest = dest.with_extension("bin.part");
    tokio::fs::write(&tmp_dest, &bytes)
        .await
        .map_err(|err| err.to_string())?;
    tokio::fs::rename(&tmp_dest, &dest)
        .await
        .map_err(|err| err.to_string())?;
    Ok(())
}

fn model_file_path(model: &str) -> Result<std::path::PathBuf, String> {
    Ok(wf_core::paths::models_dir()
        .map_err(|err| err.to_string())?
        .join(format!("ggml-{model}.bin")))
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
