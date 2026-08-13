//! Sous-commande `install-shortcut` : affiche les commandes `gsettings` à
//! lancer pour créer le raccourci clavier GNOME qui appelle
//! `speech-keyboard-cli toggle`. N'exécute rien elle-même — modifier dconf sans
//! confirmation explicite de l'utilisateur serait trop intrusif pour un simple
//! outil en ligne de commande ; il les colle lui-même dans son terminal.

use std::process::Command;

const SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const KEYBINDINGS_KEY: &str = "custom-keybindings";
const DEFAULT_ACCELERATOR: &str = "<Super><Shift>d";

pub fn print_gnome_install_instructions(accelerator: Option<&str>) {
    let accelerator = accelerator.unwrap_or(DEFAULT_ACCELERATOR);

    // Ne jamais écraser des raccourcis personnalisés déjà configurés. On lit
    // donc la liste existante plutôt que de supposer qu'elle est vide, et on
    // choisit le premier emplacement `customN` encore libre.
    let existing = list_existing_custom_keybinding_paths();
    let slot = next_free_slot(&existing);
    let path =
        format!("/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom{slot}/");

    println!("Raccourci GNOME pour basculer la dictée (appelle `speech-keyboard-cli toggle`).");
    println!("Copiez-collez ces commandes dans un terminal :");
    println!();
    println!(
        "gsettings set {SCHEMA} {KEYBINDINGS_KEY} \"{}\"",
        updated_list_literal(&existing, &path)
    );
    println!("gsettings set {SCHEMA}.custom-keybinding:{path} name 'Speech Keyboard'");
    println!("gsettings set {SCHEMA}.custom-keybinding:{path} command 'speech-keyboard-cli toggle'");
    println!("gsettings set {SCHEMA}.custom-keybinding:{path} binding '{accelerator}'");
    println!();
    if existing.is_empty() {
        println!(
            "Aucun raccourci personnalisé existant détecté : emplacement custom{slot} utilisé."
        );
    } else {
        println!(
            "{} raccourci(s) personnalisé(s) existant(s) conservé(s) ; nouvel emplacement : custom{slot}.",
            existing.len()
        );
    }
}

fn list_existing_custom_keybinding_paths() -> Vec<String> {
    let Ok(output) = Command::new("gsettings")
        .args(["get", SCHEMA, KEYBINDINGS_KEY])
        .output()
    else {
        // gsettings absent : on part d'une liste vide, au pire l'utilisateur
        // ajustera l'emplacement à la main avant de coller les commandes.
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_gsettings_array(&String::from_utf8_lossy(&output.stdout))
}

/// Analyse une sortie `gsettings get` de type tableau de chaînes, ex.
/// `['/org/.../custom0/']` ou `@as []` pour une liste vide.
fn parse_gsettings_array(raw: &str) -> Vec<String> {
    raw.trim()
        .trim_start_matches("@as")
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|item| item.trim().trim_matches('\'').to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

fn next_free_slot(existing: &[String]) -> u32 {
    (0..)
        .find(|slot| {
            let marker = format!("/custom{slot}/");
            !existing.iter().any(|path| path.contains(&marker))
        })
        .unwrap_or(0)
}

fn updated_list_literal(existing: &[String], new_path: &str) -> String {
    let mut items: Vec<String> = existing.iter().map(|p| format!("'{p}'")).collect();
    items.push(format!("'{new_path}'"));
    format!("[{}]", items.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_empty_gsettings_array() {
        assert_eq!(parse_gsettings_array("@as []"), Vec::<String>::new());
    }

    #[test]
    fn parses_gsettings_array_with_existing_entries() {
        let raw = "['/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/']";
        assert_eq!(
            parse_gsettings_array(raw),
            vec![
                "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/"
                    .to_string()
            ]
        );
    }

    #[test]
    fn picks_the_first_free_slot_skipping_existing_ones() {
        let existing = vec![
            "/org/.../custom-keybindings/custom0/".to_string(),
            "/org/.../custom-keybindings/custom1/".to_string(),
        ];
        assert_eq!(next_free_slot(&existing), 2);
    }

    #[test]
    fn free_slot_is_zero_when_nothing_exists() {
        assert_eq!(next_free_slot(&[]), 0);
    }

    #[test]
    fn updated_list_literal_preserves_existing_entries() {
        let existing = vec!["/org/.../custom0/".to_string()];
        let literal = updated_list_literal(&existing, "/org/.../custom1/");
        assert_eq!(literal, "['/org/.../custom0/', '/org/.../custom1/']");
    }
}
