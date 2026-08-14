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

/// Résultat d'une session, pour la colonne `outcome` de `stats_sessions`.
/// `Empty` couvre les déclenchements sans parole (raccourci frôlé, micro
/// coupé) ; `Error` les échecs réels du moteur — deux problèmes différents,
/// à ne jamais confondre dans les métriques de fiabilité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionOutcome {
    Ok,
    Empty,
    Error,
}

impl SessionOutcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            SessionOutcome::Ok => "ok",
            SessionOutcome::Empty => "empty",
            SessionOutcome::Error => "error",
        }
    }
}

/// Nouvelle ligne de statistiques à insérer — mémoire longue de l'usage,
/// distincte de [`NewSession`] : elle ne porte **aucun contenu** (ni texte,
/// ni chemin audio). C'est cette absence de contenu, et elle seule, qui
/// l'autorise à survivre à `delete_session`, `purge_older_than` et
/// `clear_all`.
#[derive(Debug, Clone)]
pub struct NewStatsSession {
    pub session_id: String,
    /// Horodatage Unix (secondes) du début de la session.
    pub created_at: i64,
    pub word_count: u32,
    pub char_count: u32,
    /// Durée totale de la session, silences compris.
    pub session_ms: i64,
    /// Durée cumulée des segments retenus par le VAD — le dénominateur
    /// honnête du débit (mots/minute), contrairement à `session_ms`.
    pub speech_ms: i64,
    /// Temps de calcul cumulé passé dans le moteur, succès et échecs confondus.
    pub compute_ms: i64,
    pub segments: u32,
    /// Identique à [`NewSession::engine`] (même chaîne composée
    /// `backend:modèle`), pour rester cohérent avec ce qu'affiche déjà
    /// l'historique.
    pub engine: String,
    /// Identifiant de modèle seul (sans le backend), utile pour agréger
    /// « par modèle » sans reparser `engine`.
    pub model: Option<String>,
    pub language: String,
    pub app_version: String,
    pub outcome: SessionOutcome,
    /// [`wf_stt::error::SttError::kind`] du dernier échec de segment de
    /// cette session, `None` si `outcome != Error`.
    pub error_kind: Option<String>,
    /// Coût cloud de cette dictée, en micro-unités de devise (10⁻⁶ €),
    /// **figé** au tarif en vigueur quand elle a commencé. `0` pour le
    /// moteur local, qui n'est pas facturé. Aucun agrégat ne le recalcule
    /// jamais : changer le tarif dans les réglages ne réécrit pas le passé.
    pub cost_micros: i64,
    /// Le tarif qui a produit `cost_micros`, en micro-unités par minute —
    /// gardé pour que chaque ligne reste auditable (« au tarif de 0,006
    /// €/min »). `None` pour le local, et pour les dictées cloud
    /// antérieures au suivi des coûts : coût *inconnu*, à ne pas confondre
    /// avec un coût nul.
    pub price_micros_per_min: Option<i64>,
}
