//! Outil de dépannage : vérifie qu'une clé API STT cloud est bien présente
//! dans le trousseau de l'OS, sans jamais l'afficher en clair (aperçu
//! masqué uniquement).
//!
//! Usage : `cargo run --example check_stt_cloud_api_key -p wf-core -- [fournisseur]`
//! (`groq` par défaut ; chaque fournisseur a sa propre clé).

fn main() {
    let provider = std::env::args().nth(1).unwrap_or_else(|| "groq".to_string());
    match wf_core::keyring::get_stt_cloud_api_key(&provider) {
        Ok(Some(key)) => {
            let len = key.chars().count();
            println!(
                "Clé présente pour « {provider} » ({len} caractères) : {}",
                mask(&key)
            );
        }
        Ok(None) => {
            println!("Aucune clé enregistrée pour « {provider} ».");
        }
        Err(err) => {
            eprintln!("erreur : {err}");
            std::process::exit(1);
        }
    }
}

fn mask(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 8 {
        return "*".repeat(chars.len());
    }
    let start: String = chars[..4].iter().collect();
    let end: String = chars[chars.len() - 4..].iter().collect();
    format!("{start}…{end}")
}
