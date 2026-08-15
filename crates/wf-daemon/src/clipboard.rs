use std::sync::{Arc, Mutex};

use crate::error::{DaemonError, DaemonResult};

/// Poignée vers le presse-papier système (sortie texte Linux = presse-papier
/// seul).
///
/// **L'instance `arboard::Clipboard` doit rester en vie aussi longtemps que le
/// daemon.** Sous X11 (et sous GNOME Wayland via XWayland, Mutter relayant la
/// sélection X11 aux clients natifs), c'est le processus propriétaire de la
/// sélection qui la sert aux autres clients : `arboard` démarre un thread
/// interne dès sa création pour répondre à ces requêtes, et le contenu
/// disparaît dès que l'instance est détruite. On la construit donc une seule
/// fois au démarrage du daemon et on la garde en vie dans cette poignée
/// partagée plutôt que d'en recréer une par copie.
#[derive(Clone)]
pub struct ClipboardHandle {
    inner: Arc<Mutex<arboard::Clipboard>>,
}

impl ClipboardHandle {
    pub fn new() -> DaemonResult<Self> {
        let clipboard = arboard::Clipboard::new()?;
        Ok(Self {
            inner: Arc::new(Mutex::new(clipboard)),
        })
    }

    /// Copie le texte dans le presse-papier. Effectué dans une tâche
    /// bloquante : les allers-retours du protocole X11 ne doivent pas
    /// geler l'exécuteur async.
    pub async fn set_text(&self, text: String) -> DaemonResult<()> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let mut clipboard = inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            clipboard.set_text(text).map_err(DaemonError::Clipboard)
        })
        .await
        .map_err(|join_err| DaemonError::TaskJoin(join_err.to_string()))?
    }
}
