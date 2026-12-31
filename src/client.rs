//! Talking to a running daemon over its control socket.

use anyhow::Result;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

#[cfg(unix)]
async fn connect(socket: &Path) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(socket).await
}

#[cfg(windows)]
async fn connect(
    socket: &Path,
) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    const ERROR_PIPE_BUSY: i32 = 231;
    let mut attempts = 0;
    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(socket) {
            // All instances are taken for a moment; the daemon adds another.
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && attempts < 20 => {
                attempts += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            result => return result,
        }
    }
}

/// Whether a daemon answers on this socket.
pub async fn is_running(socket: &Path) -> bool {
    connect(socket).await.is_ok()
}

async fn open(socket: &Path) -> Result<impl AsyncRead + AsyncWrite + Unpin> {
    connect(socket).await.map_err(|e| {
        anyhow::anyhow!(
            "Cannot connect to daemon at {} ({}). Is it running? Start with: voicr daemon",
            socket.display(),
            e
        )
    })
}

async fn send(stream: &mut (impl AsyncWrite + Unpin), command: &serde_json::Value) -> Result<()> {
    stream.write_all(format!("{command}\n").as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

/// Send one command, then pass each event the daemon sends to `on_event` until
/// that returns false or the daemon hangs up.
pub async fn request(
    socket: &Path,
    command: &serde_json::Value,
    mut on_event: impl FnMut(&str) -> bool,
) -> Result<()> {
    let mut stream = open(socket).await?;
    send(&mut stream, command).await?;

    let mut lines = BufReader::new(stream).lines();
    while let Some(line) = lines.next_line().await? {
        if !on_event(&line) {
            break;
        }
    }
    Ok(())
}

/// Send one command without waiting for an answer.
pub async fn request_only(socket: &Path, command: &serde_json::Value) -> Result<()> {
    let mut stream = open(socket).await?;
    send(&mut stream, command).await
}

/// The `type` field of an event line.
pub fn event_type(line: &str) -> String {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|event| Some(event.get("type")?.as_str()?.to_string()))
        .unwrap_or_default()
}

/// Tell a running daemon, if there is one, that the config file has changed.
pub async fn notify_config_changed() {
    let socket = crate::paths::socket_path();
    let command = serde_json::json!({"cmd": "reload"});
    let reload = request(&socket, &command, |line| {
        !matches!(event_type(line).as_str(), "ok" | "error")
    });
    // No daemon, or one that is busy: it reads the file when it next starts.
    let _ = tokio::time::timeout(Duration::from_secs(2), reload).await;
}
