//! Lance le daemon en autonome, sans interface graphique, pour tester la
//! capture, la transcription et l'IPC.
//!
//! Usage : `cargo run --example daemon -p wf-daemon`

#[tokio::main]
async fn main() {
    wf_core::logging::init_logging();

    if let Err(err) = wf_daemon::run().await {
        eprintln!("erreur fatale du daemon: {err}");
        std::process::exit(1);
    }
}
