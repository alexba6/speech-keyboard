//! Outil de dépannage : enregistre la clé API du backend STT cloud dans le
//! trousseau de l'OS depuis le terminal.
//!
//! Usage : `cargo run --example set_stt_cloud_api_key -p wf-core -- [fournisseur]`
//! (`groq` par défaut), puis coller la clé quand elle est demandée (la
//! saisie n'est pas ré-affichée).

use std::io::{self, Write};

fn main() {
    let provider = std::env::args().nth(1).unwrap_or_else(|| "groq".to_string());
    print!("Clé API pour « {provider} » : ");
    io::stdout().flush().ok();

    // Désactive l'écho du terminal le temps de la saisie, sur les systèmes qui
    // le permettent (best effort : `stty` peut ne pas être disponible).
    let echo_was_disabled = std::process::Command::new("stty")
        .arg("-echo")
        .status()
        .map(|status| status.success())
        .unwrap_or(false);

    let mut key = String::new();
    io::stdin()
        .read_line(&mut key)
        .expect("lecture de la clé depuis l'entrée standard");

    if echo_was_disabled {
        std::process::Command::new("stty").arg("echo").status().ok();
        println!(); // la touche Entrée n'a pas été échoée
    }

    let key = key.trim();
    if key.is_empty() {
        eprintln!("erreur : clé vide, rien n'a été enregistré");
        std::process::exit(1);
    }

    wf_core::keyring::set_stt_cloud_api_key(&provider, key).unwrap_or_else(|err| {
        eprintln!("erreur : {err}");
        std::process::exit(1);
    });

    println!("Clé enregistrée dans le trousseau de l'OS pour « {provider} ».");
}
