use crate::paths::runtime_socket_path;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("daemon is not running (socket: {0})")]
    NotRunning(PathBuf),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Protocol(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    Status,
    ShowDonut {
        #[serde(default)]
        files: Vec<PathBuf>,
        #[serde(default)]
        drag: bool,
    },
    StartJob {
        files: Vec<PathBuf>,
        target_format: String,
        #[serde(default)]
        combine: bool,
        #[serde(default)]
        quality: Option<u8>,
        #[serde(default)]
        grayscale: bool,
    },
    TogglePause,
    SetPaused {
        paused: bool,
    },
    ReloadConfig,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok {
        #[serde(default)]
        message: String,
    },
    Status {
        paused: bool,
        active_jobs: u64,
        completed_jobs: u64,
        failed_jobs: u64,
        donut_open: bool,
        evdev_active: bool,
        version: String,
    },
    Error {
        message: String,
    },
}

/// Sends a single newline-delimited JSON request to `filecastd` and reads its response.
pub fn send_request(req: &IpcRequest) -> Result<IpcResponse, IpcError> {
    send_request_to(&runtime_socket_path(), req)
}

pub fn send_request_to(socket_path: &Path, req: &IpcRequest) -> Result<IpcResponse, IpcError> {
    if !socket_path.exists() {
        return Err(IpcError::NotRunning(socket_path.to_path_buf()));
    }
    let mut stream = UnixStream::connect(socket_path).map_err(|_| IpcError::NotRunning(socket_path.to_path_buf()))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    reader.read_line(&mut reply)?;
    if reply.trim().is_empty() {
        return Err(IpcError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "empty reply from daemon",
        )));
    }
    Ok(serde_json::from_str(&reply)?)
}
