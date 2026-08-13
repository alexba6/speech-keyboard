/// Nouvelle entrée d'historique à insérer (horodatage, texte, durée, moteur,
/// langue, chemin audio relatif au répertoire des enregistrements).
#[derive(Debug, Clone)]
pub struct NewSession {
    pub id: String,
    /// Horodatage Unix (secondes).
    pub created_at: i64,
    pub text: String,
    pub duration_ms: i64,
    pub engine: String,
    pub language: String,
    /// Chemin relatif au répertoire des enregistrements ([`crate::Store::recordings_dir`]),
    /// `None` si la conservation audio était désactivée pour cette session.
    pub audio_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionRecord {
    pub id: String,
    pub created_at: i64,
    pub text: String,
    pub duration_ms: i64,
    pub engine: String,
    pub language: String,
    pub audio_path: Option<String>,
}
