//! Raccourci clavier GNOME qui appelle `speech-keyboard-cli toggle`. Partagé
//! entre `wf-cli` (sous-commande `install-shortcut`, affiche les commandes sans
//! les exécuter — modifier dconf sans confirmation explicite serait trop
//! intrusif pour un simple outil en ligne de commande) et `apps/wf-app` (bouton
//! d'installation dans les réglages : un clic explicite de l'utilisateur, donc
//! là on peut exécuter directement).

use std::process::Command;

const SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const KEYBINDINGS_KEY: &str = "custom-keybindings";
pub const DEFAULT_ACCELERATOR: &str = "<Super><Shift>d";

/// Les quatre commandes `gsettings` nécessaires pour installer le raccourci,
/// calculées une seule fois (ne jamais écraser des raccourcis personnalisés
/// déjà configurés, d'où la lecture de la liste existante pour choisir le
/// premier emplacement `customN` libre). Chaque commande est un argv complet
/// (`argv[0]` = `"gsettings"`), directement utilisable pour l'affichage
/// (jointure par espace) ou l'exécution (`Command::new`).
pub struct Plan {
    pub path: String,
    pub slot: u32,
    pub is_first_custom_keybinding: bool,
    pub commands: Vec<Vec<String>>,
}

/// Calcule le plan d'installation sans rien exécuter (interroge `gsettings`
/// en lecture seule pour connaître les raccourcis déjà configurés).
pub fn plan(accelerator: &str) -> Plan {
    let existing = list_existing_custom_keybinding_paths();
    let slot = next_free_slot(&existing);
    let path =
        format!("/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom{slot}/");

    let commands = vec![
        vec![
            "gsettings".to_string(),
            "set".to_string(),
            SCHEMA.to_string(),
            KEYBINDINGS_KEY.to_string(),
            updated_list_literal(&existing, &path),
        ],
        vec![
            "gsettings".to_string(),
            "set".to_string(),
            format!("{SCHEMA}.custom-keybinding:{path}"),
            "name".to_string(),
            "Speech Keyboard".to_string(),
        ],
        vec![
            "gsettings".to_string(),
            "set".to_string(),
            format!("{SCHEMA}.custom-keybinding:{path}"),
            "command".to_string(),
            "speech-keyboard-cli toggle".to_string(),
        ],
        vec![
            "gsettings".to_string(),
            "set".to_string(),
            format!("{SCHEMA}.custom-keybinding:{path}"),
            "binding".to_string(),
            accelerator.to_string(),
        ],
    ];

    Plan {
        path,
        slot,
        is_first_custom_keybinding: existing.is_empty(),
        commands,
    }
}

/// Exécute les commandes du plan. Réservé aux contextes où l'utilisateur
/// vient de déclencher l'action explicitement (bouton de réglages) : jamais
/// appelé depuis `wf-cli`, qui se contente d'afficher les commandes.
pub fn install(plan: &Plan) -> Result<(), String> {
    for argv in &plan.commands {
        let status = Command::new(&argv[0])
            .args(&argv[1..])
            .status()
            .map_err(|err| format!("échec du lancement de gsettings : {err}"))?;
        if !status.success() {
            return Err(format!(
                "gsettings a échoué (code {}) sur : {}",
                status.code().map_or("inconnu".to_string(), |c| c.to_string()),
                argv.join(" ")
            ));
        }
    }
    Ok(())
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

    #[test]
    fn plan_builds_four_commands_targeting_the_first_free_slot() {
        // Ne dépend pas de l'état réel de gsettings sur la machine de test :
        // vérifie seulement la forme du plan, pas le contenu exact du
        // premier argument (qui reflète l'état système).
        let result = plan(DEFAULT_ACCELERATOR);
        assert_eq!(result.commands.len(), 4);
        assert!(result.path.contains(&format!("custom{}", result.slot)));
        assert!(result.commands[3].contains(&DEFAULT_ACCELERATOR.to_string()));
    }
}
