//! Types de lecture pour les agrégats de `stats_sessions` : la période
//! demandée, et la forme des trois réponses (vue d'ensemble, calendrier, détail
//! d'un jour). Les méthodes qui les produisent vivent dans `lib.rs`, à côté du
//! reste de `impl Store` — ce module ne porte que les formes de données.

/// Période demandée pour [`crate::Store::stats_overview`]. `All` n'a pas de
/// période de comparaison : il n'y a pas de « avant » du tout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatsRange {
    Last7Days,
    Last30Days,
    Last12Months,
    All,
}

impl StatsRange {
    /// Accepte les identifiants utilisés côté interface (`7d`, `30d`,
    /// `12m`, `all`). Pas de `serde` ici : `wf-store` n'en dépend pas (voir
    /// [`crate::SessionRecord`], qui n'en dérive pas non plus) — c'est aux
    /// appelants à l'interface de traduire ce qu'ils reçoivent.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "7d" => Some(Self::Last7Days),
            "30d" => Some(Self::Last30Days),
            "12m" => Some(Self::Last12Months),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    /// Bornes unix `[from, to)` de la période à partir de `now`, et de la
    /// période de comparaison immédiatement précédente, de même durée.
    /// `None` en troisième position pour [`Self::All`].
    pub(crate) fn bounds(self, now: i64) -> (i64, i64, Option<(i64, i64)>) {
        const DAY: i64 = 86_400;
        let span = match self {
            Self::Last7Days => 7 * DAY,
            Self::Last30Days => 30 * DAY,
            Self::Last12Months => 365 * DAY,
            Self::All => return (i64::MIN, now, None),
        };
        (now - span, now, Some((now - 2 * span, now - span)))
    }
}

/// Les quatre chiffres de tête (niveau 1 du catalogue de métriques).
/// N'agrège que les sessions abouties (`outcome = 'ok'`) : une session vide
/// ou en échec ne produit ni mot ni parole à mesurer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatsOverview {
    pub words_total: i64,
    /// `None` pour [`StatsRange::All`], qui n'a pas de période précédente à
    /// comparer.
    pub words_previous_period: Option<i64>,
    pub sessions_total: i64,
    pub speech_ms_total: i64,
    /// Jours consécutifs actifs jusqu'à aujourd'hui inclus ; `0` si la série
    /// est rompue (aucune dictée aboutie aujourd'hui, même si hier l'était).
    pub current_streak_days: i64,
    pub longest_streak_days: i64,
}

/// Un point du calendrier d'activité — un par jour *actif*, jamais un pour
/// chaque jour de la période (les jours vides sont absents, la grille les
/// reconstitue).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayPoint {
    pub date: String,
    pub count: i64,
    pub words: i64,
    pub speech_ms: i64,
}

/// Détail affiché dans le tiroir de jour du calendrier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayDetail {
    pub date: String,
    pub count: i64,
    pub words: i64,
    pub speech_ms: i64,
    pub first_created_at: i64,
    pub last_created_at: i64,
    /// Coût cloud de la journée, en micro-unités de devise. Somme des coûts
    /// figés à l'époque (voir [`crate::NewStatsSession::cost_micros`]), sur
    /// **toutes** les issues et pas seulement les dictées abouties : une
    /// session vide ou en échec après un appel réussi a quand même été
    /// facturée, contrairement aux mots et à la parole qui, eux, ne
    /// comptent que les succès.
    pub cost_micros: i64,
    /// Parmi `count`, combien ont encore une ligne dans `sessions` — pour ne
    /// jamais proposer un lien vers l'historique qui ne mènerait nulle part.
    /// Une dictée peut avoir été supprimée ou purgée sans que sa ligne de
    /// statistiques ne bouge, par construction (les deux tables ne se suivent
    /// jamais).
    pub still_in_history: i64,
}

/// Durée d'une dictée (`session_ms`, silences compris) répartie en quatre
/// tranches, sur la période demandée. Distingue « je dicte des messages »
/// de « je dicte des documents » — un usage différent, pas juste un nombre
/// différent (catalogue de métriques, niveau 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DurationBuckets {
    /// < 10 s.
    pub under_10s: i64,
    /// 10 s – 30 s.
    pub s10_30: i64,
    /// 30 s – 2 min.
    pub s30_2m: i64,
    /// ≥ 2 min.
    pub over_2m: i64,
}

/// Répartition des issues de session sur la période. Les `empty` sont des
/// déclenchements sans parole (raccourci frôlé, micro coupé) ; les `error`
/// sont de vrais échecs du moteur — deux problèmes différents, jamais
/// confondus dans un seul taux (catalogue de métriques, niveau 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReliabilityBreakdown {
    pub ok: i64,
    pub empty: i64,
    pub error: i64,
}

/// Répartition local / cloud, en mots et en sessions, sur la période — et
/// ce que le cloud a coûté sur la même période.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EngineBreakdown {
    pub local_words: i64,
    pub local_sessions: i64,
    pub cloud_words: i64,
    pub cloud_sessions: i64,
    /// Coût cloud de la période, en micro-unités de devise (10⁻⁶ €). Somme
    /// de coûts figés au tarif de leur époque : deux périodes tarifées
    /// différemment s'additionnent sans que rien ne soit recalculé.
    ///
    /// Compte **toutes** les issues, pas seulement les dictées abouties :
    /// l'argent dépensé sur une session vide l'est tout autant (voir
    /// [`DayDetail::cost_micros`]).
    pub cloud_cost_micros: i64,
    /// Dictées cloud de la période dont le coût est *inconnu* — antérieures
    /// au suivi des coûts, donc sans tarif enregistré. Tant qu'il y en a,
    /// `cloud_cost_micros` est un minorant, et l'interface doit le dire
    /// plutôt que de laisser croire à un total complet.
    pub cloud_unpriced_sessions: i64,
}

/// Facteur temps réel constaté pour un modèle, sur la période — la même mesure
/// que celle affichée dans les réglages du moteur, mais historisée par modèle
/// plutôt que remise à zéro à chaque rechargement.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPerformance {
    pub model: String,
    pub speech_ms: i64,
    pub compute_ms: i64,
}

/// Le reste du catalogue de métriques (niveaux 2 et 3), sur la période
/// demandée — un seul aller-retour plutôt que six, à l'image de
/// [`StatsOverview`].
#[derive(Debug, Clone, PartialEq)]
pub struct StatsDetails {
    /// Mots dictés par heure locale (0..23), sessions abouties seulement.
    pub hourly_words: [i64; 24],
    /// Mots dictés par jour de la semaine (0 = lundi), sessions abouties
    /// seulement.
    pub weekday_words: [i64; 7],
    pub duration_buckets: DurationBuckets,
    pub reliability: ReliabilityBreakdown,
    pub engine_breakdown: EngineBreakdown,
    /// Trié par volume de parole décroissant : le modèle le plus utilisé
    /// en tête.
    pub model_performance: Vec<ModelPerformance>,
}

/// Records absolus (niveau 4 du catalogue), jamais bornés à une période —
/// « depuis le premier jour » n'a de sens qu'ainsi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StatsRecords {
    pub total_words: i64,
    pub longest_dictation_words: i64,
    pub longest_dictation_ms: i64,
    /// Total dépensé en cloud depuis le premier jour, en micro-unités de
    /// devise — toutes issues confondues, comme
    /// [`EngineBreakdown::cloud_cost_micros`].
    pub total_cost_micros: i64,
    /// Dictées cloud sans tarif enregistré, depuis le premier jour : même
    /// réserve que [`EngineBreakdown::cloud_unpriced_sessions`].
    pub unpriced_cloud_sessions: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_range_identifiers() {
        assert_eq!(StatsRange::parse("7d"), Some(StatsRange::Last7Days));
        assert_eq!(StatsRange::parse("30d"), Some(StatsRange::Last30Days));
        assert_eq!(StatsRange::parse("12m"), Some(StatsRange::Last12Months));
        assert_eq!(StatsRange::parse("all"), Some(StatsRange::All));
    }

    #[test]
    fn rejects_unknown_range_identifiers() {
        assert_eq!(StatsRange::parse("90d"), None);
        assert_eq!(StatsRange::parse(""), None);
    }

    #[test]
    fn all_has_no_comparison_period() {
        assert_eq!(StatsRange::All.bounds(1_000_000).2, None);
    }

    #[test]
    fn last_7_days_compares_against_the_7_days_before() {
        let now = 100 * 86_400;
        let (from, to, compare) = StatsRange::Last7Days.bounds(now);
        assert_eq!((from, to), (93 * 86_400, now));
        assert_eq!(compare, Some((86 * 86_400, 93 * 86_400)));
    }
}
