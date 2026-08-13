//! Fenêtre de réglages et d'historique : une fenêtre Tauri normale (décorée,
//! redimensionnable), contrairement à la barre flottante (`overlay.rs`). Cachée
//! au lancement : l'icône de zone de notification (`tray.rs`) l'affiche à la
//! demande, en ciblant l'onglet voulu via l'événement `open-tab`. Fermer la
//! fenêtre (croix) la cache plutôt que de la détruire — l'application continue
//! de tourner dans la zone de notification, et rouvrir la fenêtre n'a pas
//! besoin de la reconstruire.

use tauri::{WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

pub fn create_settings_window(app: &tauri::AppHandle) -> tauri::Result<WebviewWindow> {
    let window = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("settings.html".into()))
        .title("Speech Keyboard — Réglages et historique")
        .inner_size(760.0, 600.0)
        .min_inner_size(560.0, 420.0)
        .visible(false)
        .build()?;

    let hide_on_close = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = hide_on_close.hide();
        }
    });

    Ok(window)
}
