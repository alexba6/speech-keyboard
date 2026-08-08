use tracing_subscriber::EnvFilter;

/// Initialise `tracing` avec un filtre lu depuis `RUST_LOG` (ex:
/// `RUST_LOG=wf=debug`), en repli sur `info` pour toutes les crates du
/// projet. Les logs incluent la cible et le numéro de ligne pour rester
/// exploitables en développement.
///
/// À appeler une seule fois, au tout début du `main` de chaque binaire.
pub fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("wf=info"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .with_line_number(true)
        .init();
}
