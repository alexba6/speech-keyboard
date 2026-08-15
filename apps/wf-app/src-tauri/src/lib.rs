//! Shell Tauri v2 : embarque `wf-daemon` en process et affiche la barre
//! flottante et la fenêtre de réglages/historique.

mod commands;
mod overlay;
mod settings_window;
mod tray;

use tauri::{Emitter, Manager};
use wf_core::config::{Config, OverlayAnchor};
use wf_core::events::{DaemonState, EngineState, Event};
use wf_ipc::protocol::Request;

#[derive(serde::Serialize)]
struct UiConfigDto {
    /// Coin d'ancrage, sérialisé tel quel (`bottom_right`…) : la barre en
    /// déduit de quel côté ouvrir son vumètre.
    anchor: OverlayAnchor,
    beep: bool,
    /// Le moteur est-il chargé et capable de transcrire ? La barre grise son
    /// bouton tant que non. Renseigné ici plutôt que par une commande
    /// séparée : c'est déjà l'instantané que la barre lit au montage, et il
    /// est relu à chaque `config-changed`.
    engine_ready: bool,
}

/// Lu par la barre flottante au montage pour savoir de quel côté de la
/// fenêtre ancrer son contenu (voir `src/App.tsx`) — la fenêtre elle-même
/// est déjà positionnée par `overlay::create_overlay_window`. Ensuite, c'est
/// l'événement `overlay-moved` qui l'annonce, à chaque dépose à la souris.
#[tauri::command]
async fn ui_config(app: tauri::AppHandle) -> UiConfigDto {
    let config = Config::load_or_init().unwrap_or_default();

    // Le daemon n'est publié qu'une fois `Daemon::init` terminé : avant ça,
    // rien n'est prêt — ce que `false` dit exactement. Cloné pour ne pas
    // garder l'emprunt sur l'état de l'application pendant l'await.
    let daemon = app
        .try_state::<wf_daemon::Daemon>()
        .map(|daemon| daemon.inner().clone());
    let engine_ready = match daemon {
        Some(daemon) => daemon.engine_report().await.status.state == EngineState::Ready,
        None => false,
    };

    UiConfigDto {
        anchor: config.ui.anchor,
        beep: config.ui.beep,
        engine_ready,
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
            overlay::overlay_drag_start,
            overlay::overlay_drag_move,
            overlay::overlay_drag_end,
            commands::get_settings,
            commands::save_settings,
            commands::list_input_devices,
            commands::api_key_status,
            commands::set_api_key,
            commands::list_providers,
            commands::list_models,
            commands::engine_status,
            commands::reload_engine,
            commands::download_model,
            commands::cancel_model_download,
            commands::delete_model,
            commands::install_gnome_shortcut,
            commands::list_history,
            commands::delete_history_entry,
            commands::clear_history,
            commands::read_audio,
            commands::stats_overview,
            commands::stats_calendar,
            commands::stats_day,
            commands::reset_stats,
            commands::export_stats,
            commands::stats_details,
            commands::stats_records,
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
            app.manage(commands::Downloads::default());
            app.manage(overlay::Drag::default());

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

    // La pastille croise deux informations indépendantes : l'état de la
    // session et la disponibilité du moteur. Elles arrivent par deux
    // événements distincts, il faut donc garder les deux dernières valeurs
    // connues plutôt que de déduire l'icône d'un seul événement.
    let mut session_state = DaemonState::Idle;
    let mut engine_state = EngineState::Loading;
    let mut indicator = tray::Indicator::Loading;

    let mut events = daemon.subscribe();
    loop {
        match events.recv().await {
            Ok(event) => {
                match &event {
                    Event::StateChanged { state } => session_state = *state,
                    Event::EngineStatus { status } => engine_state = status.state,
                    _ => {}
                }
                let next = match engine_state {
                    EngineState::Ready => tray::Indicator::from_state(session_state),
                    EngineState::Loading => tray::Indicator::Loading,
                    EngineState::Failed => tray::Indicator::Unavailable,
                };
                // Comparé plutôt qu'appliqué à chaque fois : `rms_level`
                // arrive une trentaine de fois par seconde pendant une
                // dictée, et redessiner la pastille à ce rythme serait
                // gratuit.
                if next != indicator {
                    indicator = next;
                    if let Some(tray) = &tray {
                        tray::update_icon(tray, indicator);
                    }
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
