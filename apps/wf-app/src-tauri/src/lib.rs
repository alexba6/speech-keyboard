//! Shell Tauri v2 : embarque `wf-daemon` en process et affiche la barre
//! flottante et la fenêtre de réglages/historique.

mod commands;
mod overlay;
mod settings_window;
mod tray;

use tauri::{Emitter, Manager};
use wf_core::config::{Config, OverlayAnchor};
use wf_core::events::Event;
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
        // Doit rester le premier plugin enregistré (contrat du plugin).
        //
        // Sans lui, lancer l'application alors qu'une instance tourne déjà
        // — cas courant dès que le service systemd la démarre à l'ouverture
        // de session — donne deux daemons qui se disputent le micro, deux
        // barres flottantes et deux pastilles. La seconde instance ne peut
        // même pas servir l'IPC : `remove_orphan_socket` (wf-ipc) refuse à
        // raison de voler le socket d'un daemon vivant, et elle tourne donc
        // à moitié. On préfère rendre la main à l'instance en place.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            tracing::info!("seconde instance détectée : affichage de la fenêtre existante");
            if let Some(window) = app.get_webview_window("settings") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            ui_config,
            toggle,
            commands::get_settings,
            commands::save_settings,
            commands::list_input_devices,
            commands::api_key_status,
            commands::set_api_key,
            commands::model_status,
            commands::download_model,
            commands::install_gnome_shortcut,
            commands::list_history,
            commands::delete_history_entry,
            commands::clear_history,
            commands::read_audio,
        ])
        .setup(|app| {
            let config = Config::load_or_init()?;
            overlay::create_overlay_window(app.handle(), &config)?;
            settings_window::create_settings_window(app.handle())?;

            let store = wf_store::Store::open(
                &wf_core::paths::database_file()?,
                wf_core::paths::recordings_dir()?,
            )?;
            app.manage(store);

            // Sous GNOME, l'icône dépend de l'extension AppIndicator, pas
            // garantie sur toutes les distributions/DE. Son absence ne doit pas
            // empêcher le reste de l'application de démarrer (raccourci clavier
            // et barre flottante restent utilisables sans elle).
            let tray = match tray::create_tray(app.handle()) {
                Ok(tray) => Some(tray),
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "impossible de créer l'icône de zone de notification (extension AppIndicator absente ?) ; l'application continue sans elle"
                    );
                    None
                }
            };

            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                run_daemon(app_handle, tray).await;
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// Initialise le daemon embarqué, le rend accessible aux commandes Tauri
/// (bouton d'enregistrement, rechargement de config), sert l'IPC pour `wf-cli`
/// en tâche de fond, et relaie chaque événement du bus à **toutes** les
/// fenêtres (barre flottante, mais aussi la vue historique des réglages, qui
/// doit se mettre à jour en direct à la fin d'une session) ainsi qu'à l'icône
/// de zone de notification (état reflété par l'icône). Ne rend la main que si
/// le daemon échoue à s'initialiser ou si le bus d'événements se ferme.
async fn run_daemon(app_handle: tauri::AppHandle, tray: Option<tauri::tray::TrayIcon>) {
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
                if let (Event::StateChanged { state }, Some(tray)) = (&event, &tray) {
                    tray::update_icon(tray, *state);
                }
                let _ = app_handle.emit("wf-event", &event);
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                tracing::warn!(skipped, "des fenêtres ont raté des événements");
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
        }
    }
}
