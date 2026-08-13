//! Icône de zone de notification : ouvrir les réglages ou l'historique,
//! basculer la dictée, quitter. Icône reflétant l'état (repos / enregistrement
//! / transcription).
//!
//! Sous GNOME, l'affichage dépend de l'extension AppIndicator (présente par
//! défaut sur Ubuntu, pas garantie ailleurs). `create_tray` propage l'erreur à
//! l'appelant plutôt que de paniquer : `run()` la journalise et continue sans
//! icône plutôt que de bloquer toute l'application (le raccourci clavier et la
//! barre restent utilisables).

use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIcon,
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager,
};
use wf_core::events::DaemonState;
use wf_ipc::protocol::Request;

const IDLE_ICON: &[u8] = include_bytes!("../icons/tray-idle.png");
const RECORDING_ICON: &[u8] = include_bytes!("../icons/tray-recording.png");
const TRANSCRIBING_ICON: &[u8] = include_bytes!("../icons/tray-transcribing.png");

const OPEN_SETTINGS: &str = "open-settings";
const OPEN_HISTORY: &str = "open-history";
const TOGGLE: &str = "toggle";
const QUIT: &str = "quit";

pub fn create_tray(app: &AppHandle) -> tauri::Result<TrayIcon> {
    let open_settings = MenuItem::with_id(app, OPEN_SETTINGS, "Ouvrir les réglages", true, None::<&str>)?;
    let open_history = MenuItem::with_id(app, OPEN_HISTORY, "Ouvrir l'historique", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, TOGGLE, "Basculer la dictée (pause/reprise)", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT, "Quitter", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;

    let menu = Menu::with_items(
        app,
        &[&open_settings, &open_history, &separator, &toggle, &separator, &quit],
    )?;

    TrayIconBuilder::new()
        .icon(tauri::image::Image::from_bytes(IDLE_ICON)?)
        .menu(&menu)
        .tooltip("Speech Keyboard")
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN_SETTINGS => show_settings_tab(app, "settings"),
            OPEN_HISTORY => show_settings_tab(app, "history"),
            TOGGLE => {
                // Le daemon n'est géré qu'une fois `Daemon::init` terminé
                // (lib.rs) : un clic pendant le démarrage (amorçage du
                // modèle local, plusieurs secondes) ne doit pas paniquer,
                // juste être sans effet.
                let Some(daemon) = app.try_state::<wf_daemon::Daemon>() else {
                    return;
                };
                let daemon = daemon.inner().clone();
                tauri::async_runtime::spawn(async move {
                    daemon.handle_request(Request::Toggle).await;
                });
            }
            QUIT => app.exit(0),
            _ => {}
        })
        .build(app)
}

fn show_settings_tab(app: &AppHandle, tab: &str) {
    let Some(window) = app.get_webview_window("settings") else {
        return;
    };
    let _ = window.show();
    let _ = window.set_focus();
    let _ = window.emit("open-tab", tab);
}

/// Met à jour l'icône pour refléter l'état du daemon (repos / enregistrement /
/// transcription). Sans effet notable si `create_tray` a échoué à créer l'icône
/// plus tôt (voir l'en-tête du fichier) : l'appel reste silencieux plutôt que
/// de faire planter la boucle d'événements.
pub fn update_icon(tray: &TrayIcon, state: DaemonState) {
    let bytes = match state {
        DaemonState::Idle => IDLE_ICON,
        DaemonState::Recording => RECORDING_ICON,
        DaemonState::Transcribing => TRANSCRIBING_ICON,
    };
    match tauri::image::Image::from_bytes(bytes) {
        Ok(icon) => {
            let _ = tray.set_icon(Some(icon));
        }
        Err(err) => tracing::warn!(error = %err, "échec de la mise à jour de l'icône de zone de notification"),
    }
}
