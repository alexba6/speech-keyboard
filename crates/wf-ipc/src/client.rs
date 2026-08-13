use tokio::io::BufReader;

use crate::error::IpcResult;
use crate::protocol::{Request, Response};
use crate::wire::{read_message, write_message};

/// Envoie une requête au daemon et attend sa réponse. Ouvre une connexion
/// dédiée à chaque appel : `wf-cli` est relancé à chaque appui de touche, il
/// n'y a pas de connexion persistante à maintenir.
pub async fn send_request(request: &Request) -> IpcResult<Response> {
    use tokio::net::UnixStream;

    use crate::address::unix_socket_path;
    use crate::error::IpcError;

    let path = unix_socket_path()?;
    let stream = UnixStream::connect(&path)
        .await
        .map_err(IpcError::Connect)?;
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    write_message(&mut write_half, request).await?;
    read_message(&mut reader).await
}
