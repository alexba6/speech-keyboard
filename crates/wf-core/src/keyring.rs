//! Accès au trousseau de l'OS pour la clé API du backend STT cloud (jamais en
//! clair dans le fichier de configuration TOML). Centralisé ici plutôt que dans
//! `wf-stt` car les réglages devront eux aussi lire et écrire cette clé, sans
//! avoir à dépendre de `wf-stt` pour autant.

use keyring::Entry;

use crate::error::{WfError, WfResult};

const SERVICE: &str = "speech-keyboard";
const STT_CLOUD_API_KEY_USERNAME: &str = "stt-cloud-api-key";

fn entry() -> WfResult<Entry> {
    Entry::new(SERVICE, STT_CLOUD_API_KEY_USERNAME).map_err(WfError::Keyring)
}

/// Lit la clé API du backend STT cloud. `Ok(None)` si aucune clé n'a encore
/// été configurée : ce n'est pas une erreur, juste un état initial normal.
pub fn get_stt_cloud_api_key() -> WfResult<Option<String>> {
    match entry()?.get_password() {
        Ok(password) => Ok(Some(password)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(WfError::Keyring(err)),
    }
}

/// Enregistre la clé API du backend STT cloud dans le trousseau de l'OS.
pub fn set_stt_cloud_api_key(api_key: &str) -> WfResult<()> {
    entry()?.set_password(api_key).map_err(WfError::Keyring)
}
