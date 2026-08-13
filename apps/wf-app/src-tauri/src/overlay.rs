//! Création de la fenêtre de la barre flottante : sans décoration,
//! transparente, toujours au-dessus, positionnée selon l'ancrage configuré.
//!
//! La fenêtre garde une taille fixe (celle de la barre étendue) pour toute la
//! session : les deux tailles (pastille au repos, barre étendue en
//! enregistrement) sont une affaire de CSS côté frontend (transition sur le
//! contenu), pas de redimensionnement natif — plus simple, et compatible avec
//! le découpage d'entrée XShape (la région cliquable ne dépend que du contenu
//! visible, pas de la taille de la fenêtre).

use tauri::{WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use wf_core::config::{Config, OverlayAnchor};

/// Largeur/hauteur de la fenêtre, en pixels logiques : celle de la barre
/// étendue, la plus grande des deux tailles.
pub const WINDOW_WIDTH: f64 = 340.0;
pub const WINDOW_HEIGHT: f64 = 64.0;

/// Taille du bouton d'enregistrement, en pixels — **doit rester synchronisée
/// avec `--record-button-size` implicite dans `src/App.css`** (`.record-button`
/// largeur/hauteur). C'est la seule zone cliquable de la fenêtre (XShape,
/// voir `apply_linux_window_type_hint`) : elle reste à position fixe (bord
/// gauche ou droit, centrée verticalement) quel que soit l'état, pour que la
/// région d'entrée n'ait jamais besoin d'être recalculée en cours de session.
pub const BUTTON_SIZE: f64 = 26.0;

pub fn create_overlay_window(app: &tauri::AppHandle, config: &Config) -> tauri::Result<WebviewWindow> {
    let (x, y) = anchored_position(app, config)?;

    let window = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("index.html".into()))
        .title("Speech Keyboard")
        .inner_size(WINDOW_WIDTH, WINDOW_HEIGHT)
        // WebKitGTK impose une hauteur naturelle minimale (~200px) tant que
        // la page n'a pas fini de charger : sans ce plancher explicitement
        // abaissé, GTK agrandit la fenêtre au-delà de la taille demandée.
        .min_inner_size(WINDOW_WIDTH, WINDOW_HEIGHT)
        .position(x, y)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(config.ui.overlay_enabled)
        .build()?;

    #[cfg(target_os = "linux")]
    apply_linux_window_type_hint(&window, x, y, config)?;

    tracing::debug!(
        requested_width = WINDOW_WIDTH,
        requested_height = WINDOW_HEIGHT,
        inner_size = ?window.inner_size(),
        outer_size = ?window.outer_size(),
        outer_position = ?window.outer_position(),
        scale_factor = ?window.scale_factor(),
        "fenêtre de la barre créée"
    );

    Ok(window)
}

/// `decorations(false)` seul ne suffit pas sous GNOME/Mutter : la fenêtre
/// reste de type `_NET_WM_WINDOW_TYPE_NORMAL` et Mutter lui réserve quand
/// même une bande de décoration invisible (`_NET_FRAME_EXTENTS`), qui
/// gonfle la fenêtre au-delà de la taille demandée. La faire passer pour un
/// dock (type de fenêtre que les WM ne décorent jamais) corrige ça.
///
/// Règle aussi deux autres points :
/// - **Absence de focus** : `set_accept_focus(false)` positionne le champ
///   `input` de `WM_HINTS` à `False` (le WM ne donne jamais le focus
///   clavier à cette fenêtre, même sur clic) et `set_focus_on_map(false)`
///   évite en plus toute prise de focus à l'affichage. Sans ça, cliquer le
///   bouton d'enregistrement volerait le focus à l'application cible et le
///   `Ctrl+V` final partirait au mauvais endroit.
/// - **Click-through partiel** : XShape (`input_shape_combine_region`, côté
///   GDK) restreint la région qui reçoit les clics au seul rectangle du
///   bouton d'enregistrement (position fixe, voir [`BUTTON_SIZE`]) ; le
///   reste de la fenêtre (vumètre, texte, fond transparent) laisse passer
///   les clics vers l'application en dessous.
#[cfg(target_os = "linux")]
fn apply_linux_window_type_hint(
    window: &WebviewWindow,
    x: f64,
    y: f64,
    config: &Config,
) -> tauri::Result<()> {
    use gtk::prelude::{ContainerExt, GtkWindowExt, WidgetExt};

    let gtk_window = window.gtk_window()?;
    gtk_window.set_type_hint(gdk::WindowTypeHint::Dock);
    gtk_window.set_accept_focus(false);
    gtk_window.set_focus_on_map(false);

    // `WebviewWindowBuilder::inner_size`/`min_inner_size` ne suffisent pas :
    // le widget WebKitGTK réclame une hauteur naturelle d'environ 200px, et
    // GTK ne laisse jamais la fenêtre parente descendre sous la taille
    // minimale réclamée par son contenu — imposer la taille sur la seule
    // fenêtre ne change rien tant que le widget enfant n'accepte pas, lui
    // aussi, d'être plus petit.
    gtk_window.set_size_request(WINDOW_WIDTH as i32, WINDOW_HEIGHT as i32);
    if let Ok(vbox) = window.default_vbox() {
        vbox.set_size_request(WINDOW_WIDTH as i32, WINDOW_HEIGHT as i32);
        for child in vbox.children() {
            child.set_size_request(WINDOW_WIDTH as i32, WINDOW_HEIGHT as i32);
        }
    }
    gtk_window.resize(WINDOW_WIDTH as i32, WINDOW_HEIGHT as i32);

    // Le repositionnement ci-dessus change la taille après que
    // `WebviewWindowBuilder::position` a placé la fenêtre en tenant compte
    // de l'ancienne taille négociée (~200px de haut) : la repositionner
    // nous-mêmes, une fois la taille définitive connue, pour un ancrage
    // exact au bord de l'écran.
    gtk_window.move_(x as i32, y as i32);

    apply_input_shape(&gtk_window, config);

    Ok(())
}

/// Restreint la zone cliquable de la fenêtre au rectangle du bouton
/// d'enregistrement via XShape (région d'entrée GDK). Sans effet si le
/// serveur X ne supporte pas les input shapes (log un avertissement plutôt
/// que d'échouer : la fenêtre reste alors intégralement cliquable, un repli
/// dégradé mais fonctionnel).
#[cfg(target_os = "linux")]
fn apply_input_shape(gtk_window: &gtk::ApplicationWindow, config: &Config) {
    use gtk::prelude::WidgetExt;

    let Some(gdk_window) = WidgetExt::window(gtk_window) else {
        tracing::warn!("fenêtre non réalisée : impossible d'appliquer la région XShape");
        return;
    };
    if !gdk_window.display().supports_input_shapes() {
        tracing::warn!(
            "le serveur X ne supporte pas les input shapes : la fenêtre reste intégralement cliquable"
        );
        return;
    }

    let side_right = matches!(
        config.ui.anchor,
        OverlayAnchor::TopRight | OverlayAnchor::BottomRight
    );
    let button_x = if side_right {
        (WINDOW_WIDTH - BUTTON_SIZE) as i32
    } else {
        0
    };
    let button_y = ((WINDOW_HEIGHT - BUTTON_SIZE) / 2.0) as i32;

    let region = cairo::Region::create_rectangle(&cairo::RectangleInt::new(
        button_x,
        button_y,
        BUTTON_SIZE as i32,
        BUTTON_SIZE as i32,
    ));
    gdk_window.input_shape_combine_region(&region, 0, 0);
}

/// Position (coin haut-gauche de la fenêtre, pixels logiques) telle que la
/// fenêtre soit ancrée au coin configuré, à `margin_px` du bord de l'écran
/// principal.
fn anchored_position(app: &tauri::AppHandle, config: &Config) -> tauri::Result<(f64, f64)> {
    let monitor = app
        .primary_monitor()?
        .ok_or_else(|| tauri::Error::AssetNotFound("aucun moniteur détecté".to_string()))?;
    let scale = monitor.scale_factor();
    let monitor_size = monitor.size().to_logical::<f64>(scale);
    let margin = f64::from(config.ui.margin_px);

    Ok(match config.ui.anchor {
        OverlayAnchor::TopLeft => (margin, margin),
        OverlayAnchor::TopRight => (monitor_size.width - WINDOW_WIDTH - margin, margin),
        OverlayAnchor::BottomLeft => (margin, monitor_size.height - WINDOW_HEIGHT - margin),
        OverlayAnchor::BottomRight => (
            monitor_size.width - WINDOW_WIDTH - margin,
            monitor_size.height - WINDOW_HEIGHT - margin,
        ),
    })
}
