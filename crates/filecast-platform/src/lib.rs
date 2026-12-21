pub mod history;
pub mod ipc;
pub mod paths;
pub mod trash;

pub use history::{HistoryEntry, append_entry, history_path, read_recent};
pub use ipc::{IpcRequest, IpcResponse, send_request};
pub use paths::{
    ensure_private_dir, lock_path, runtime_dir, runtime_socket_path, xdg_cache_home,
    xdg_config_home, xdg_data_home,
};
pub use trash::{TrashError, move_to_trash};
