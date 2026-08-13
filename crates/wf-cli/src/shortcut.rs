//! Sous-commande `install-shortcut` : affiche les commandes `gsettings` à
//! lancer pour créer le raccourci clavier GNOME qui appelle
//! `speech-keyboard-cli toggle`. N'exécute rien elle-même — modifier dconf sans
//! confirmation explicite de l'utilisateur serait trop intrusif pour un simple
//! outil en ligne de commande ; il les colle lui-même dans son terminal. Le
//! calcul du plan est partagé avec le bouton d'installation des réglages
//! (`wf_core::shortcut`), qui lui l'exécute directement.

use wf_core::shortcut::{self, DEFAULT_ACCELERATOR};

pub fn print_gnome_install_instructions(accelerator: Option<&str>) {
    let accelerator = accelerator.unwrap_or(DEFAULT_ACCELERATOR);
    let plan = shortcut::plan(accelerator);

    println!("Raccourci GNOME pour basculer la dictée (appelle `speech-keyboard-cli toggle`).");
    println!("Copiez-collez ces commandes dans un terminal :");
    println!();
    for command in &plan.commands {
        println!("{}", format_command(command));
    }
    println!();
    if plan.is_first_custom_keybinding {
        println!(
            "Aucun raccourci personnalisé existant détecté : emplacement custom{} utilisé.",
            plan.slot
        );
    } else {
        println!(
            "Emplacement custom{} utilisé (les raccourcis personnalisés existants sont conservés).",
            plan.slot
        );
    }
}

/// Réécrit un argv en une ligne de commande shell copiable-collable : seul
/// le dernier argument (valeur) contient des caractères nécessitant des
/// guillemets (espaces, apostrophes du littéral de liste gsettings).
fn format_command(argv: &[String]) -> String {
    let (value, rest) = argv.split_last().expect("argv gsettings non vide");
    format!("{} \"{}\"", rest.join(" "), value.replace('"', "\\\""))
}
