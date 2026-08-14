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

const PREPARING_ICON: &[u8] = include_bytes!("../icons/tray-preparing.png");
const IDLE_ICON: &[u8] = include_bytes!("../icons/tray-idle.png");
const RECORDING_ICON: &[u8] = include_bytes!("../icons/tray-recording.png");
const TRANSCRIBING_ICON: &[u8] = include_bytes!("../icons/tray-transcribing.png");

/// Ce que la pastille montre. Ce n'est pas tout à fait [`DaemonState`] : la
/// dictée n'est possible qu'une fois le moteur chargé, et ce préalable dure
/// plusieurs secondes au démarrage (ou indéfiniment si le modèle manque). Une
/// pastille verte « prêt » pendant ce temps promettait quelque chose de faux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indicator {
    /// Moteur en cours de chargement : rien n'est encore dictable.
    Loading,
    /// Moteur en échec : rien n'est dictable tant que ce n'est pas réglé.
    Unavailable,
    Idle,
    Recording,
    Transcribing,
}

impl Indicator {
    /// L'échec partage la pastille bleue du chargement : le vert dirait
    /// « prêt », le rouge et l'orange sont pris par la dictée en cours. Ce
    /// qu'ils ont en commun — « pas dictable » — est ce que la couleur doit
    /// dire ; l'infobulle et la fenêtre de réglages disent la différence.
    fn icon(self) -> &'static [u8] {
        match self {
            Indicator::Loading | Indicator::Unavailable => PREPARING_ICON,
            Indicator::Idle => IDLE_ICON,
            Indicator::Recording => RECORDING_ICON,
            Indicator::Transcribing => TRANSCRIBING_ICON,
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            Indicator::Loading => "Speech Keyboard — chargement du moteur…",
            Indicator::Unavailable => "Speech Keyboard — moteur indisponible",
            Indicator::Idle => "Speech Keyboard — prêt",
            Indicator::Recording => "Speech Keyboard — enregistrement",
            Indicator::Transcribing => "Speech Keyboard — transcription",
        }
    }

    /// Indicateur correspondant à un état de session, une fois le moteur prêt.
    pub fn from_state(state: DaemonState) -> Self {
        match state {
            DaemonState::Idle => Indicator::Idle,
            DaemonState::Recording => Indicator::Recording,
            DaemonState::Transcribing => Indicator::Transcribing,
        }
    }
}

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

    // L'icône démarre sur « préparation » : au lancement, le moteur est
    // toujours en cours de chargement (`Daemon::init`).
    TrayIconBuilder::new()
        .icon(tauri::image::Image::from_bytes(Indicator::Loading.icon())?)
        .menu(&menu)
        .tooltip(Indicator::Loading.tooltip())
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

/// Met à jour l'icône et son infobulle. Sans effet notable si `create_tray` a
/// échoué à créer l'icône plus tôt (voir l'en-tête du fichier) : l'appel reste
/// silencieux plutôt que de faire planter la boucle d'événements.
pub fn update_icon(tray: &TrayIcon, indicator: Indicator) {
    match tauri::image::Image::from_bytes(indicator.icon()) {
        Ok(icon) => {
            let _ = tray.set_icon(Some(icon));
            let _ = tray.set_tooltip(Some(indicator.tooltip()));
        }
        Err(err) => tracing::warn!(error = %err, "échec de la mise à jour de l'icône de zone de notification"),
    }
}
