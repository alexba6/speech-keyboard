//! Shell Tauri v2 : embarque `wf-daemon` en process et affiche la barre
//! flottante.

mod overlay;

use tauri::{Emitter, Manager};
use wf_core::config::{Config, OverlayAnchor};
use wf_ipc::protocol::Request;

#[derive(serde::Serialize)]
struct UiConfigDto {
    anchor: &'static str,
    beep: bool,
}

/// Lu par la barre flottante au montage pour savoir dans quel coin de la
/// fenêtre ancrer son contenu (voir `src/App.tsx`) — la fenêtre elle-même
/// est déjà positionnée par `overlay::create_overlay_window`.
#[tauri::command]
fn ui_config() -> UiConfigDto {
    let config = Config::load_or_init().unwrap_or_default();
    UiConfigDto {
        anchor: match config.ui.anchor {
            OverlayAnchor::TopLeft => "top-left",
            OverlayAnchor::TopRight => "top-right",
            OverlayAnchor::BottomLeft => "bottom-left",
            OverlayAnchor::BottomRight => "bottom-right",
        },
        beep: config.ui.beep,
    }
}

/// Bascule l'enregistrement en appelant directement le daemon embarqué (pas
/// d'IPC réseau interne) — c'est le clic sur le bouton de la barre flottante,
/// le raccourci clavier passe toujours par `wf-cli` et le socket Unix.
#[tauri::command]
async fn toggle(daemon: tauri::State<'_, wf_daemon::Daemon>) -> Result<(), String> {
    daemon.handle_request(Request::Toggle).await;
    Ok(())
}

/// Force le backend GTK/GDK sur X11 si une session Wayland est détectée. **Doit
/// être appelé avant toute initialisation graphique** : c'est pourquoi `main`
/// (pas `run`) l'appelle en tout premier, avant même la construction du
/// `tauri::Builder`. Sans effet sous X11 natif (`WAYLAND_DISPLAY` absent).
///
/// Conséquence assumée : forcer X11 vaut pour tout le process, donc aussi pour
/// la fenêtre de réglages.
#[cfg(target_os = "linux")]
pub fn force_x11_backend_if_wayland() {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        // SAFETY: appelé en tout premier dans `main`, avant la création de
        // tout thread ou l'initialisation de GTK — aucune lecture
        // concurrente de l'environnement ne peut être en cours.
        unsafe {
            std::env::set_var("GDK_BACKEND", "x11");
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    wf_core::logging::init_logging();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![ui_config, toggle])
        .setup(|app| {
            let config = Config::load_or_init()?;
            let window = overlay::create_overlay_window(app.handle(), &config)?;

            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                run_daemon(app_handle, window).await;
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// Initialise le daemon embarqué, le rend accessible aux commandes Tauri
/// (bouton d'enregistrement), sert l'IPC pour `wf-cli` en tâche de fond, et
/// relaie chaque événement du bus à la barre flottante. Ne rend la main que si
/// le daemon échoue à s'initialiser ou si le bus d'événements se ferme.
async fn run_daemon(app_handle: tauri::AppHandle, window: tauri::WebviewWindow) {
    let daemon = match wf_daemon::Daemon::init().await {
        Ok(daemon) => daemon,
        Err(err) => {
            tracing::error!(error = %err, "impossible d'initialiser le daemon");
            return;
        }
    };

    let ipc_daemon = daemon.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = ipc_daemon.serve_ipc().await {
            tracing::error!(error = %err, "le serveur IPC s'est arrêté");
        }
    });

    app_handle.manage(daemon.clone());

    let mut events = daemon.subscribe();
    loop {
        match events.recv().await {
            Ok(event) => {
                let _ = window.emit("wf-event", &event);
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                tracing::warn!(skipped, "la barre flottante a raté des événements");
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
        }
    }
}
