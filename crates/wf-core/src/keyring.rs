//! Accès au trousseau de l'OS pour les clés API des backends STT cloud (jamais
//! en clair dans le fichier de configuration TOML). Centralisé ici plutôt que
//! dans `wf-stt` car les réglages doivent eux aussi lire et écrire ces clés,
//! sans avoir à dépendre de `wf-stt` pour autant.
//!
//! **Une clé par fournisseur.** Basculer d'OpenAI à Groq et revenir ne doit
//! pas obliger à ressaisir la clé du premier : chacune vit dans sa propre
//! entrée du trousseau, nommée d'après le fournisseur.

use keyring::Entry;

use crate::error::{WfError, WfResult};

const SERVICE: &str = "speech-keyboard";

/// Nom de l'entrée unique utilisée avant que les clés ne soient séparées par
/// fournisseur. Toujours lue en dernier recours (voir
/// [`get_stt_cloud_api_key`]) : la clé déjà enregistrée par une version
/// antérieure doit continuer à fonctionner sans qu'on demande quoi que ce
/// soit à l'utilisateur.
const LEGACY_USERNAME: &str = "stt-cloud-api-key";

fn entry(username: &str) -> WfResult<Entry> {
    Entry::new(SERVICE, username).map_err(WfError::Keyring)
}

/// Nom de l'entrée d'un fournisseur donné.
fn username_for(provider: &str) -> String {
    format!("{LEGACY_USERNAME}:{provider}")
}

fn read(username: &str) -> WfResult<Option<String>> {
    match entry(username)?.get_password() {
        Ok(password) => Ok(Some(password)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(WfError::Keyring(err)),
    }
}

/// Lit la clé API d'un fournisseur. `Ok(None)` si aucune clé n'a encore été
/// configurée pour lui : ce n'est pas une erreur, juste un état initial
/// normal.
///
/// À défaut d'entrée propre au fournisseur, la clé unique des versions
/// antérieures est utilisée. Ce repli n'écrit rien : une lecture qui
/// modifierait le trousseau au passage serait une surprise, et la première
/// clé enregistrée depuis les réglages rangera de toute façon la bonne clé au
/// bon endroit.
pub fn get_stt_cloud_api_key(provider: &str) -> WfResult<Option<String>> {
    match read(&username_for(provider))? {
        Some(key) => Ok(Some(key)),
        None => read(LEGACY_USERNAME),
    }
}

/// Enregistre la clé API d'un fournisseur dans le trousseau de l'OS.
pub fn set_stt_cloud_api_key(provider: &str, api_key: &str) -> WfResult<()> {
    entry(&username_for(provider))?
        .set_password(api_key)
        .map_err(WfError::Keyring)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Les entrées de deux fournisseurs ne doivent jamais se confondre —
    /// c'est toute la raison d'être du nommage — ni empiéter sur l'entrée
    /// historique, qui reste le repli de lecture.
    #[test]
    fn each_provider_gets_its_own_keyring_entry() {
        assert_ne!(username_for("openai"), username_for("groq"));
        assert_ne!(username_for("openai"), LEGACY_USERNAME);
        assert!(username_for("groq").starts_with(LEGACY_USERNAME));
    }
}
