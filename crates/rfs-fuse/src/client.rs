use std::fs::Metadata;
use std::time::UNIX_EPOCH;
use reqwest::blocking::Client;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Dir,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    pub size: i64,
    pub mtime: i64,
}

impl Entry {
    pub fn is_file(&self) -> bool {
        if self.kind == EntryKind::File {
            return true;
        } else {
            false
        }
    }

    pub fn is_dir(&self) -> bool {
        if self.kind == EntryKind::Dir {
            return true;
        } else {
            false
        }
    }

    pub fn from_metadata(name: impl Into<String>, meta: &Metadata) -> Self {
        let kind = if meta.is_dir() {
            EntryKind::Dir
        } else {
            EntryKind::File
        };
        let size = if meta.is_dir() { 0 } else { meta.len() as i64 };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        Self {
            name: name.into(),
            kind,
            size,
            mtime,
        }
    }
}

pub struct APIClient{
    base_url: String,
    http_server: Client,
}

impl APIClient {

    pub fn new(base_url: &str) -> Self{
        Self{
            base_url: base_url.trim_end_matches('/').to_string(),
            http_server: Client::new(),
        }
    }

    pub fn list(&self, path: &str) -> Result<Vec<Entry>, libc::c_int> {
        let url = if path.is_empty(){
            format!("{}/list", self.base_url)
        } else {
            format!("{}/list/{}", self.base_url, path)
        };
        let response = self.http_server.get(&url).send().map_err(|_| libc::EIO)?;

        match response.status() {
            StatusCode::OK => response.json::<Vec<Entry>>().map_err(|_| libc::EIO),
            StatusCode::NOT_FOUND => Err(libc::ENOENT),
            StatusCode::BAD_REQUEST => Err(libc::EINVAL),
            _ => Err(libc::EIO),
        }
    }

}




