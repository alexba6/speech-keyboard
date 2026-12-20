use std::future::Future;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncWrite, BufReader};
use tracing::{debug, info, warn};

use crate::error::IpcResult;
use crate::protocol::{Request, Response};
use crate::wire::{read_message, write_message};

/// Sert le protocole IPC en boucle : accepte les connexions, lit une
/// requête JSON, appelle `handler`, écrit la réponse, referme la connexion
/// (une requête = une connexion, cohérent avec un client relancé à chaque
/// appui de touche — `wf-cli`).
///
/// Ne rend la main qu'en cas d'erreur fatale de configuration (impossible
/// de se lier, ou daemon déjà en cours d'exécution) : la boucle d'accueil
/// tourne indéfiniment sinon.
pub async fn serve<F, Fut>(handler: F) -> IpcResult<()>
where
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    let handler = Arc::new(handler);

    serve_unix(handler).await
}

async fn handle_connection<S, F, Fut>(stream: S, handler: Arc<F>) -> IpcResult<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);

    let request: Request = read_message(&mut reader).await?;
    let response = handler(request).await;
    write_message(&mut write_half, &response).await
}

async fn serve_unix<F, Fut>(handler: Arc<F>) -> IpcResult<()>
where
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    use tokio::net::UnixListener;

    use crate::address::unix_socket_path;
    use crate::error::IpcError;

    let path = unix_socket_path()?;
    remove_orphan_socket(&path)?;
    if let Some(parent) = path.parent() {
        wf_core::paths::create_private_dir(parent).map_err(IpcError::Io)?;
    }
    let listener = UnixListener::bind(&path).map_err(IpcError::Io)?;
    wf_core::paths::restrict_file(&path).map_err(IpcError::Io)?;
    info!(path = %path.display(), "serveur IPC en écoute (socket Unix)");

    loop {
        let (stream, _addr) = match listener.accept().await {
            Ok(pair) => pair,
            Err(err) => {
                warn!(error = %err, "connexion IPC refusée");
                continue;
            }
        };
        let handler = Arc::clone(&handler);
        tokio::spawn(async move {
            if let Err(err) = handle_connection(stream, handler).await {
                debug!(error = %err, "connexion IPC interrompue");
            }
        });
    }
}

/// Un fichier de socket existant peut être soit un daemon réellement en cours
/// d'exécution (ne pas lui voler son socket), soit un résidu d'un arrêt brutal
/// précédent (peut être nettoyé sans risque). On tente une connexion pour
/// distinguer les deux cas.
fn remove_orphan_socket(path: &std::path::Path) -> IpcResult<()> {
    use crate::error::IpcError;

    if !path.exists() {
        return Ok(());
    }
    match std::os::unix::net::UnixStream::connect(path) {
        Ok(_) => Err(IpcError::AlreadyRunning),
        Err(_) => {
            std::fs::remove_file(path).map_err(IpcError::Io)?;
            Ok(())
        }
    }
}
