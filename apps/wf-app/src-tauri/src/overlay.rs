//! Fenêtre de la barre flottante : sans décoration, transparente, toujours
//! au-dessus, et posée là où l'utilisateur l'a déposée à la souris.
//!
//! La fenêtre garde une taille fixe (celle de la barre étendue) pour toute la
//! session : les deux tailles (pastille au repos, barre étendue en
//! enregistrement) sont une affaire de CSS côté frontend (transition sur le
//! contenu), pas de redimensionnement natif — plus simple, et compatible avec
//! le découpage d'entrée XShape (la région cliquable ne dépend que du contenu
//! visible, pas de la taille de la fenêtre).
//!
//! # Ce qui est positionné : le bouton, pas la fenêtre
//!
//! La fenêtre fait 340px de large alors que, au repos, seul le bouton micro
//! (34px) est visible — le reste est transparent et traversé par les clics.
//! C'est donc le **bouton** que l'utilisateur attrape, déplace et voit ; la
//! position de la fenêtre s'en déduit, selon le côté où le vumètre doit
//! s'ouvrir. Toute la géométrie ci-dessous raisonne en position de bouton, et
//! c'est elle que la configuration retient ([`wf_core::config::OverlayOffset`]).

use std::sync::Mutex;

use serde::Serialize;
use tauri::{
    Emitter, LogicalPosition, Manager, Monitor, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use wf_core::config::{Config, OverlayAnchor, OverlayOffset, UiConfig};

/// Étiquette de la fenêtre, pour la retrouver depuis les commandes.
pub const WINDOW_LABEL: &str = "overlay";

/// Largeur/hauteur de la fenêtre, en pixels logiques : celle de la barre
/// étendue, la plus grande des deux tailles.
pub const WINDOW_WIDTH: f64 = 340.0;
pub const WINDOW_HEIGHT: f64 = 64.0;

/// Taille du bouton micro, en pixels — **doit rester synchronisée avec la
/// largeur/hauteur de `.record-button` dans `src/App.css`**. C'est la seule
/// zone cliquable de la fenêtre (XShape, voir
/// `apply_linux_window_type_hint`) : elle reste à position fixe (bord gauche
/// ou droit, centrée verticalement) quel que soit l'état, pour que la région
/// d'entrée n'ait jamais besoin d'être recalculée en cours de session.
pub const BUTTON_SIZE: f64 = 34.0;

/// Retrait du bouton par rapport au bord de sa fenêtre — **doit rester
/// synchronisé avec `--mic-inset` dans `src/App.css`**.
///
/// Collé au bord (retrait nul), le bouton était rogné de quelques pixels : ce
/// qu'il dessine déborde de son rectangle — l'ombre portée, l'agrandissement
/// au survol (×1,06) et celui du déplacement (×1,12) — et la webview coupe
/// tout ce qui sort de la fenêtre. Ce retrait leur laisse de la place, des
/// deux côtés puisque le bouton peut être ancré à gauche comme à droite.
///
/// Il ne change rien à l'endroit où la barre apparaît : la position retenue
/// est celle du bouton, et [`window_at`] décale la fenêtre d'autant pour
/// compenser. Il déplace en revanche la région cliquable, qui suit le bouton
/// (voir [`button_in_window`]).
pub const BUTTON_INSET: f64 = 8.0;

/// Distance à un bord d'écran sous laquelle la barre relâchée s'y aimante,
/// en pixels logiques. Poser une pastille de 34px à exactement la même
/// distance des deux fois où on la déplace est impossible à la main : sans
/// aimant, la barre finit toujours légèrement de travers.
pub const SNAP_PX: f64 = 32.0;

/// Mouvement du pointeur à partir duquel un appui sur le bouton devient un
/// déplacement (et non un clic qui bascule la dictée). Assez grand pour
/// absorber le tremblement d'un clic franc, assez petit pour que déplacer
/// n'ait pas à être un grand geste.
const DRAG_THRESHOLD_PX: f64 = 4.0;

pub fn create_overlay_window(
    app: &tauri::AppHandle,
    config: &Config,
) -> tauri::Result<WebviewWindow> {
    let (x, y) = window_position(app, &config.ui)?;

    let window = WebviewWindowBuilder::new(app, WINDOW_LABEL, WebviewUrl::App("index.html".into()))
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
    apply_linux_window_type_hint(&window, x, y, config.ui.anchor)?;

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
    anchor: OverlayAnchor,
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
    // nous-mêmes, une fois la taille définitive connue, pour un placement
    // exact.
    gtk_window.move_(x as i32, y as i32);

    apply_input_shape(&gtk_window, anchor);

    Ok(())
}

/// Applique à chaud les réglages qui décrivent la fenêtre elle-même :
/// position, côté d'ancrage, affichage. Ils étaient jusqu'ici lus une seule
/// fois à la création — les modifier dans les réglages ne se voyait qu'au
/// redémarrage suivant.
///
/// **Doit être appelée depuis le thread principal** : elle touche GTK
/// directement (comme la création, pour les raisons décrites ci-dessus), et
/// GTK n'est pas thread-safe. Les commandes Tauri asynchrones tournant sur
/// l'exécuteur tokio, l'appelant passe par `AppHandle::run_on_main_thread`.
pub fn apply_ui_config(app: &tauri::AppHandle, ui: &UiConfig) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
        return Ok(());
    };

    let (x, y) = window_position(app, ui)?;
    window.set_position(LogicalPosition::new(x, y))?;

    // La zone cliquable suit le côté d'ancrage (le bouton passe de gauche à
    // droite dans la fenêtre) : sans ça, poser la barre de l'autre côté de
    // l'écran laisserait la région d'entrée du côté opposé au bouton visible.
    #[cfg(target_os = "linux")]
    apply_input_shape(&window.gtk_window()?, ui.anchor);

    if ui.overlay_enabled {
        window.show()?;
    } else {
        window.hide()?;
    }
    Ok(())
}

/// Restreint la zone cliquable de la fenêtre au rectangle du bouton
/// d'enregistrement via XShape (région d'entrée GDK). Sans effet si le
/// serveur X ne supporte pas les input shapes (log un avertissement plutôt
/// que d'échouer : la fenêtre reste alors intégralement cliquable, un repli
/// dégradé mais fonctionnel).
#[cfg(target_os = "linux")]
fn apply_input_shape(gtk_window: &gtk::ApplicationWindow, anchor: OverlayAnchor) {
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

    let (button_x, button_y) = button_in_window(anchor);
    let region = cairo::Region::create_rectangle(&cairo::RectangleInt::new(
        button_x as i32,
        button_y as i32,
        BUTTON_SIZE as i32,
        BUTTON_SIZE as i32,
    ));
    gdk_window.input_shape_combine_region(&region, 0, 0);
}

// ---------------------------------------------------------------------------
// Géométrie
// ---------------------------------------------------------------------------

/// Un écran, en pixels **logiques** et en coordonnées globales du bureau
/// (l'origine est celle de l'écran principal, les autres écrans sont à côté).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Screen {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Screen {
    fn from_monitor(monitor: &Monitor) -> Self {
        let scale = monitor.scale_factor();
        let position = monitor.position().to_logical::<f64>(scale);
        let size = monitor.size().to_logical::<f64>(scale);
        Self {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        }
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    /// Distance du point au rectangle de l'écran (nulle s'il est dedans) :
    /// sert à rattraper une barre posée dans un trou entre deux écrans mal
    /// alignés, ou laissée hors de tout écran par un changement de matériel.
    fn distance_to(&self, x: f64, y: f64) -> f64 {
        let dx = (self.x - x).max(x - (self.x + self.width)).max(0.0);
        let dy = (self.y - y).max(y - (self.y + self.height)).max(0.0);
        dx.hypot(dy)
    }
}

/// Position du bouton micro dans la fenêtre (coin haut-gauche de son
/// rectangle) : contre le bord gauche ou droit à [`BUTTON_INSET`] près,
/// centré verticalement.
fn button_in_window(anchor: OverlayAnchor) -> (f64, f64) {
    let x = if anchor.is_right() {
        WINDOW_WIDTH - BUTTON_SIZE - BUTTON_INSET
    } else {
        BUTTON_INSET
    };
    (x, (WINDOW_HEIGHT - BUTTON_SIZE) / 2.0)
}

/// Position de la fenêtre qui place son bouton en `button`.
fn window_at(button: (f64, f64), anchor: OverlayAnchor) -> (f64, f64) {
    let (offset_x, offset_y) = button_in_window(anchor);
    (button.0 - offset_x, button.1 - offset_y)
}

/// L'écran sur lequel poser la barre : celui que la configuration nomme s'il
/// est toujours branché, sinon l'écran principal — la barre retrouve alors la
/// même position relative en attendant que son écran revienne.
fn configured_screen(app: &tauri::AppHandle, name: Option<&str>) -> tauri::Result<Screen> {
    if let Some(name) = name {
        let found = app
            .available_monitors()?
            .into_iter()
            .find(|monitor| monitor.name().is_some_and(|monitor| monitor == name));
        if let Some(monitor) = found {
            return Ok(Screen::from_monitor(&monitor));
        }
        tracing::debug!(
            monitor = name,
            "écran de la barre absent : repli sur l'écran principal"
        );
    }
    let monitor = app
        .primary_monitor()?
        .ok_or_else(|| tauri::Error::AssetNotFound("aucun moniteur détecté".to_string()))?;
    Ok(Screen::from_monitor(&monitor))
}

/// L'écran sous un point, ou le plus proche s'il n'est sur aucun (bordure
/// entre deux écrans, position héritée d'une disposition disparue).
fn screen_at(app: &tauri::AppHandle, x: f64, y: f64) -> tauri::Result<(Option<String>, Screen)> {
    let monitors = app.available_monitors()?;
    let nearest = monitors
        .iter()
        .find(|monitor| Screen::from_monitor(monitor).contains(x, y))
        .or_else(|| {
            monitors.iter().min_by(|a, b| {
                let (a, b) = (
                    Screen::from_monitor(a).distance_to(x, y),
                    Screen::from_monitor(b).distance_to(x, y),
                );
                a.total_cmp(&b)
            })
        });

    match nearest {
        Some(monitor) => Ok((monitor.name().cloned(), Screen::from_monitor(monitor))),
        None => configured_screen(app, None).map(|screen| (None, screen)),
    }
}

/// Position du bouton micro en coordonnées globales, telle que la
/// configuration la décrit : à `offset` du coin d'ancrage de son écran, ou à
/// `margin_px` des deux bords tant que la barre n'a jamais été déplacée.
///
/// La distance est bornée à l'écran : une position héritée d'une résolution
/// plus grande ne laisse jamais le bouton hors de vue.
fn button_position(screen: &Screen, ui: &UiConfig) -> (f64, f64) {
    let margin = f64::from(ui.margin_px);
    let offset = ui.offset.unwrap_or(OverlayOffset {
        x: margin,
        y: margin,
    });
    let dx = offset.x.clamp(0.0, (screen.width - BUTTON_SIZE).max(0.0));
    let dy = offset.y.clamp(0.0, (screen.height - BUTTON_SIZE).max(0.0));

    let x = if ui.anchor.is_right() {
        screen.x + screen.width - BUTTON_SIZE - dx
    } else {
        screen.x + dx
    };
    let y = if ui.anchor.is_bottom() {
        screen.y + screen.height - BUTTON_SIZE - dy
    } else {
        screen.y + dy
    };
    (x, y)
}

/// Position de la fenêtre décrite par la configuration (coin haut-gauche, en
/// pixels logiques globaux).
fn window_position(app: &tauri::AppHandle, ui: &UiConfig) -> tauri::Result<(f64, f64)> {
    let screen = configured_screen(app, ui.monitor.as_deref())?;
    Ok(window_at(button_position(&screen, ui), ui.anchor))
}

/// Traduit un bouton relâché à `(x, y)` en position persistable : coin le
/// plus proche de l'écran, et distance à ce coin.
///
/// Trois corrections y sont appliquées, dans cet ordre :
/// 1. **bornage** — le bouton est ramené entièrement dans l'écran, pour qu'un
///    geste trop généreux ne le rende pas inatteignable ;
/// 2. **choix du coin** — celui de la moitié d'écran où se trouve le centre du
///    bouton. C'est lui qui décide aussi du côté où le vumètre s'ouvrira :
///    toujours vers l'intérieur de l'écran ;
/// 3. **aimantation** — sous [`SNAP_PX`] d'un bord, la distance est ramenée
///    à la marge configurée, indépendamment sur chaque axe (on peut coller la
///    barre au bord droit tout en la gardant à mi-hauteur).
fn placement_for(
    screen: &Screen,
    button: (f64, f64),
    margin: f64,
) -> (OverlayAnchor, OverlayOffset) {
    let x = button
        .0
        .clamp(screen.x, screen.x + (screen.width - BUTTON_SIZE).max(0.0));
    let y = button
        .1
        .clamp(screen.y, screen.y + (screen.height - BUTTON_SIZE).max(0.0));

    let right = x + BUTTON_SIZE / 2.0 > screen.x + screen.width / 2.0;
    let bottom = y + BUTTON_SIZE / 2.0 > screen.y + screen.height / 2.0;

    let dx = if right {
        screen.x + screen.width - BUTTON_SIZE - x
    } else {
        x - screen.x
    };
    let dy = if bottom {
        screen.y + screen.height - BUTTON_SIZE - y
    } else {
        y - screen.y
    };

    let snap = |distance: f64| {
        if distance <= SNAP_PX {
            margin
        } else {
            distance
        }
    };
    (
        OverlayAnchor::from_sides(right, bottom),
        OverlayOffset {
            x: snap(dx),
            y: snap(dy),
        },
    )
}

// ---------------------------------------------------------------------------
// Glisser-déposer
// ---------------------------------------------------------------------------

/// Déplacement de la barre en cours, entre l'appui et le relâchement du
/// bouton micro. Un seul à la fois (une seule souris, un seul bouton).
#[derive(Default)]
pub struct Drag(Mutex<Option<Grab>>);

struct Grab {
    /// Position du pointeur à l'appui, en coordonnées d'écran globales.
    pointer: (f64, f64),
    /// Position du bouton micro à l'appui, dans les mêmes coordonnées.
    origin: (f64, f64),
    /// Position courante du bouton, suivie au fil du geste.
    button: (f64, f64),
    /// Côté d'ancrage **figé** pour la durée du geste : le recalculer en
    /// cours de route ferait sauter le bouton d'un bord à l'autre de sa
    /// fenêtre — donc de 306px sous le pointeur. Le côté définitif est
    /// décidé au relâchement.
    anchor: OverlayAnchor,
    /// Marge configurée, retenue à l'appui pour l'aimantation finale.
    margin: f64,
    /// Le seuil a-t-il été franchi ? Sinon, le geste n'était qu'un clic.
    moved: bool,
}

impl Drag {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Grab>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Ce que la barre annonce aux fenêtres quand elle a été déposée : de quoi
/// mettre à jour l'orientation du vumètre (barre flottante) et le formulaire
/// de réglages, sans relire le fichier de configuration.
#[derive(Clone, Serialize)]
struct OverlayMoved {
    anchor: OverlayAnchor,
    monitor: Option<String>,
    offset: OverlayOffset,
}

/// Début d'un appui sur le bouton micro. La position de départ du bouton est
/// prise dans la configuration plutôt que demandée à la fenêtre : c'est elle
/// qui l'a placée, et cette source ne dépend d'aucun appel graphique depuis
/// un thread de commande.
#[tauri::command]
pub fn overlay_drag_start(
    app: tauri::AppHandle,
    drag: tauri::State<'_, Drag>,
    screen_x: f64,
    screen_y: f64,
) -> Result<(), String> {
    let config = Config::load_or_init().map_err(|err| err.to_string())?;
    let screen =
        configured_screen(&app, config.ui.monitor.as_deref()).map_err(|err| err.to_string())?;
    let origin = button_position(&screen, &config.ui);

    *drag.lock() = Some(Grab {
        pointer: (screen_x, screen_y),
        origin,
        button: origin,
        anchor: config.ui.anchor,
        margin: f64::from(config.ui.margin_px),
        moved: false,
    });
    Ok(())
}

/// Suit le pointeur. Sans effet tant que le seuil n'est pas franchi : le
/// tremblement d'un clic franc ne doit pas décaler la barre d'un pixel. Rend
/// `true` une fois le geste reconnu comme un déplacement — c'est ce qui fait
/// passer le curseur en « main qui tient » côté barre, sans dupliquer le
/// seuil dans le frontend.
///
/// La fenêtre est déplacée par `set_position`, qui relaie la demande à la
/// boucle principale — cette commande peut donc tourner sur n'importe quel
/// thread, contrairement aux appels GTK directs.
#[tauri::command]
pub fn overlay_drag_move(
    app: tauri::AppHandle,
    drag: tauri::State<'_, Drag>,
    screen_x: f64,
    screen_y: f64,
) -> Result<bool, String> {
    let mut guard = drag.lock();
    let Some(grab) = guard.as_mut() else {
        return Ok(false);
    };

    let delta = (screen_x - grab.pointer.0, screen_y - grab.pointer.1);
    if !grab.moved {
        if delta.0.hypot(delta.1) < DRAG_THRESHOLD_PX {
            return Ok(false);
        }
        grab.moved = true;
    }
    grab.button = (grab.origin.0 + delta.0, grab.origin.1 + delta.1);
    let (x, y) = window_at(grab.button, grab.anchor);
    drop(guard);

    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        window
            .set_position(LogicalPosition::new(x, y))
            .map_err(|err| err.to_string())?;
    }
    Ok(true)
}

/// Fin du geste. Rend `true` si la barre a été déplacée — le frontend en
/// déduit qu'il ne doit pas basculer la dictée : c'était un déplacement, pas
/// un clic.
///
/// C'est ici que la position est arrêtée (écran, coin, aimantation) puis
/// écrite : une seule écriture du fichier de configuration par déplacement,
/// pas une par pixel parcouru.
#[tauri::command]
pub async fn overlay_drag_end(
    app: tauri::AppHandle,
    drag: tauri::State<'_, Drag>,
) -> Result<bool, String> {
    // La valeur est sortie du mutex avant tout `await` : un garde de mutex
    // standard ne traverse pas un point d'attente.
    let Some(grab) = drag.lock().take() else {
        return Ok(false);
    };
    if !grab.moved {
        return Ok(false);
    }

    let center = (
        grab.button.0 + BUTTON_SIZE / 2.0,
        grab.button.1 + BUTTON_SIZE / 2.0,
    );
    let (monitor, screen) = screen_at(&app, center.0, center.1).map_err(|err| err.to_string())?;
    let (anchor, offset) = placement_for(&screen, grab.button, grab.margin);

    let mut config = Config::load_or_init().map_err(|err| err.to_string())?;
    config.ui.anchor = anchor;
    config.ui.monitor = monitor.clone();
    config.ui.offset = Some(offset);
    let path = wf_core::paths::config_file().map_err(|err| err.to_string())?;
    config.save(&path).map_err(|err| err.to_string())?;

    tracing::debug!(
        ?anchor,
        ?monitor,
        offset_x = offset.x,
        offset_y = offset.y,
        "barre déposée"
    );

    // Le déplacement suivi à la souris a gardé le côté d'ancrage de départ :
    // c'est ce dernier placement qui applique le côté définitif, donc la
    // position exacte de la fenêtre et sa région cliquable.
    let ui = config.ui.clone();
    let app_handle = app.clone();
    app.run_on_main_thread(move || {
        if let Err(err) = apply_ui_config(&app_handle, &ui) {
            tracing::warn!(error = %err, "impossible de reposer la barre flottante");
        }
    })
    .map_err(|err| err.to_string())?;

    let _ = app.emit(
        "overlay-moved",
        OverlayMoved {
            anchor,
            monitor,
            offset,
        },
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANCHORS: [OverlayAnchor; 4] = [
        OverlayAnchor::TopLeft,
        OverlayAnchor::TopRight,
        OverlayAnchor::BottomLeft,
        OverlayAnchor::BottomRight,
    ];

    /// Un écran unique en 1920×1080, à l'origine du bureau.
    fn screen() -> Screen {
        Screen {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        }
    }

    fn ui(anchor: OverlayAnchor, offset: Option<OverlayOffset>) -> UiConfig {
        UiConfig {
            anchor,
            offset,
            margin_px: 24,
            ..UiConfig::default()
        }
    }

    #[test]
    fn an_untouched_bar_sits_at_the_configured_margin_of_its_corner() {
        let button = button_position(&screen(), &ui(OverlayAnchor::BottomRight, None));
        assert_eq!(
            button,
            (1920.0 - BUTTON_SIZE - 24.0, 1080.0 - BUTTON_SIZE - 24.0)
        );
    }

    /// Le va-et-vient position → placement → position doit être neutre :
    /// c'est ce qui garantit que la barre est encore là au redémarrage
    /// suivant, au pixel près.
    #[test]
    fn a_dropped_position_survives_the_round_trip_through_the_config() {
        let screen = screen();
        for button in [(400.0, 300.0), (1500.0, 900.0), (60.0, 800.0)] {
            let (anchor, offset) = placement_for(&screen, button, 24.0);
            let restored = button_position(&screen, &ui(anchor, Some(offset)));
            assert_eq!(restored, button, "bouton posé en {button:?}");
        }
    }

    #[test]
    fn the_corner_follows_the_half_of_the_screen_the_bar_was_dropped_in() {
        let screen = screen();
        let cases = [
            ((100.0, 100.0), OverlayAnchor::TopLeft),
            ((1800.0, 100.0), OverlayAnchor::TopRight),
            ((100.0, 1000.0), OverlayAnchor::BottomLeft),
            ((1800.0, 1000.0), OverlayAnchor::BottomRight),
        ];
        for (button, expected) in cases {
            assert_eq!(
                placement_for(&screen, button, 24.0).0,
                expected,
                "{button:?}"
            );
        }
    }

    /// Posée à quelques pixels d'un bord, la barre s'y colle exactement — et
    /// seulement sur l'axe concerné : la hauteur choisie à la main est
    /// conservée telle quelle.
    #[test]
    fn a_bar_dropped_near_an_edge_snaps_to_the_margin_on_that_axis_only() {
        let (anchor, offset) = placement_for(&screen(), (6.0, 500.0), 24.0);
        assert_eq!(anchor, OverlayAnchor::TopLeft);
        assert_eq!(offset.x, 24.0);
        assert_eq!(offset.y, 500.0);
    }

    #[test]
    fn a_bar_dropped_past_the_edge_is_brought_back_on_screen() {
        let screen = screen();
        let (anchor, offset) = placement_for(&screen, (-400.0, 2000.0), 24.0);
        assert_eq!(anchor, OverlayAnchor::BottomLeft);
        let (x, y) = button_position(&screen, &ui(anchor, Some(offset)));
        assert!(x >= 0.0 && x + BUTTON_SIZE <= screen.width, "x = {x}");
        assert!(y >= 0.0 && y + BUTTON_SIZE <= screen.height, "y = {y}");
    }

    /// Une position enregistrée sur un écran plus grand ne doit pas laisser
    /// le bouton hors de vue sur un écran plus petit — la distance au coin
    /// est bornée à l'écran courant.
    #[test]
    fn a_position_inherited_from_a_larger_screen_stays_visible() {
        let small = Screen {
            x: 0.0,
            y: 0.0,
            width: 1280.0,
            height: 720.0,
        };
        let config = ui(
            OverlayAnchor::TopLeft,
            Some(OverlayOffset {
                x: 1800.0,
                y: 1000.0,
            }),
        );
        let (x, y) = button_position(&small, &config);
        assert!(x + BUTTON_SIZE <= small.width, "x = {x}");
        assert!(y + BUTTON_SIZE <= small.height, "y = {y}");
    }

    /// La fenêtre s'étend du côté où le vumètre s'ouvre : à droite de l'écran
    /// elle part vers la gauche, et le bouton reste exactement là où il a été
    /// posé — le retrait du bouton dans sa fenêtre est compensé, pas subi.
    #[test]
    fn the_window_extends_inward_from_the_button() {
        let button = (1500.0, 300.0);
        for anchor in ANCHORS {
            let (x, y) = window_at(button, anchor);
            let (inside_x, inside_y) = button_in_window(anchor);
            assert_eq!((x + inside_x, y + inside_y), button, "{anchor:?}");
        }
        assert_eq!(
            window_at(button, OverlayAnchor::TopRight).0,
            button.0 - (WINDOW_WIDTH - BUTTON_SIZE - BUTTON_INSET)
        );
        assert_eq!(
            window_at(button, OverlayAnchor::TopLeft).0,
            button.0 - BUTTON_INSET
        );
    }

    /// Le bouton ne touche jamais le bord de sa fenêtre : ce qu'il dessine
    /// au-delà de son rectangle — ombre portée, agrandissement au survol et
    /// pendant le déplacement — serait sinon rogné net par la webview.
    #[test]
    fn the_button_keeps_room_on_every_side_of_its_window() {
        for anchor in ANCHORS {
            let (x, y) = button_in_window(anchor);
            assert!(x >= BUTTON_INSET, "{anchor:?} : {x} à gauche");
            assert!(
                x + BUTTON_SIZE + BUTTON_INSET <= WINDOW_WIDTH,
                "{anchor:?} : {x} à droite"
            );
            assert!(y >= BUTTON_INSET, "{anchor:?} : {y} en haut");
            assert!(
                y + BUTTON_SIZE + BUTTON_INSET <= WINDOW_HEIGHT,
                "{anchor:?} : {y} en bas"
            );
        }
    }

    #[test]
    fn a_point_between_two_screens_belongs_to_the_nearest_one() {
        let left = screen();
        let right = Screen {
            x: 1920.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        assert!(right.contains(2000.0, 500.0));
        assert_eq!(left.distance_to(1000.0, 500.0), 0.0);
        assert!(left.distance_to(2000.0, 500.0) > 0.0);
        assert!(right.distance_to(2000.0, 500.0) < left.distance_to(2000.0, 500.0));
    }
}
