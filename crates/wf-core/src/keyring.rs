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

/// Préfixe commun des entrées du trousseau.
const USERNAME_PREFIX: &str = "stt-cloud-api-key";

fn entry(username: &str) -> WfResult<Entry> {
    Entry::new(SERVICE, username).map_err(WfError::Keyring)
}

/// Nom de l'entrée d'un fournisseur donné.
fn username_for(provider: &str) -> String {
    format!("{USERNAME_PREFIX}:{provider}")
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
/// Jamais de repli sur la clé d'un autre fournisseur : elle partirait vers un
/// serveur auquel l'utilisateur ne l'a pas confiée.
pub fn get_stt_cloud_api_key(provider: &str) -> WfResult<Option<String>> {
    read(&username_for(provider))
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

    /// Les entrées de deux fournisseurs ne doivent jamais se confondre : une clé
    /// n'est envoyée qu'au service pour lequel elle a été enregistrée.
    #[test]
    fn each_provider_gets_its_own_keyring_entry() {
        assert_ne!(username_for("openai"), username_for("groq"));
        assert_ne!(username_for("self-hosted"), username_for("custom"));
        assert_eq!(username_for("groq"), "stt-cloud-api-key:groq");
    }
}
