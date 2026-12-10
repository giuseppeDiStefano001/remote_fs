use std::{env, path::PathBuf};

pub struct ServerConfig {
    pub root: PathBuf,
    pub listen: String,
}

impl ServerConfig {
    pub fn from_env() -> Self {
        let root = env::var_os("RFS_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data"));
        let listen = env::var("RFS_LISTEN").unwrap_or_else(|_| "127.0.0.1:3000".to_owned());
        Self { root, listen }
    }
}
