use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::{IpcError, IpcResult};

/// Écrit une valeur en une seule ligne JSON compacte (jamais de retour à la
/// ligne littéral à l'intérieur, cf. les tests de `protocol`).
pub(crate) async fn write_message<W, T>(writer: &mut W, value: &T) -> IpcResult<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut line = serde_json::to_string(value)?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

/// Lit une ligne JSON et la désérialise. `Err(ConnectionClosed)` si l'autre
/// partie a fermé la connexion avant d'envoyer quoi que ce soit.
pub(crate) async fn read_message<R, T>(reader: &mut R) -> IpcResult<T>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    let mut line = String::new();
    let bytes_read = reader.read_line(&mut line).await?;
    if bytes_read == 0 {
        return Err(IpcError::ConnectionClosed);
    }
    Ok(serde_json::from_str(line.trim_end())?)
}
