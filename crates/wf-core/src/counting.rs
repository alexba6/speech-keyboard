//! Comptage de mots pour les statistiques d'usage (`stats_sessions`) : une
//! implémentation unique, versionnée, pour que le total d'aujourd'hui et
//! celui d'il y a un an restent comparables même si l'algorithme évolue.

/// Version de [`count_words`]. Toute ligne de `stats_sessions` porte cette
/// valeur au moment de son écriture (colonne `counter_ver`) : un changement
/// d'algorithme se voit dans les données plutôt que de réécrire l'histoire
/// en silence.
pub const COUNTER_VERSION: i64 = 1;

/// Nombre de mots en dessous duquel un résultat de dictée est traité comme
/// s'il était vide (pas de copie presse-papier, pas d'entrée d'historique) :
/// un déclenchement accidentel du raccourci ou une hallucination Whisper
/// produit typiquement un seul mot, jamais une phrase.
pub const MIN_SIGNIFICANT_WORDS: u32 = 2;

/// Compte les mots et les caractères d'un texte transcrit.
///
/// Un « mot » est un jeton séparé par des blancs Unicode contenant au moins
/// un caractère alphanumérique — la ponctuation isolée (`--`, `...`) ne
/// compte pas. L'apostrophe et le trait d'union à l'intérieur d'un mot
/// (« aujourd'hui », « peut-être ») ne le coupent pas puisqu'on ne découpe
/// que sur les blancs.
pub fn count_words(text: &str) -> (u32, u32) {
    let char_count = text.chars().count() as u32;
    let word_count = text
        .split_whitespace()
        .filter(|token| token.chars().any(char::is_alphanumeric))
        .count() as u32;
    (word_count, char_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_words_separated_by_whitespace() {
        assert_eq!(count_words("bonjour le monde").0, 3);
    }

    #[test]
    fn apostrophe_and_hyphen_do_not_split_a_word() {
        assert_eq!(count_words("aujourd'hui peut-être").0, 2);
    }

    #[test]
    fn punctuation_only_tokens_do_not_count() {
        assert_eq!(count_words("bonjour -- monde ...").0, 2);
    }

    #[test]
    fn empty_text_counts_as_zero() {
        assert_eq!(count_words(""), (0, 0));
    }

    #[test]
    fn char_count_counts_unicode_scalar_values_not_bytes() {
        assert_eq!(count_words("café").1, 4);
    }
}
