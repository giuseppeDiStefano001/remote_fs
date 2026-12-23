use reqwest::StatusCode;
use reqwest::blocking::{Client, Response};
use serde::{Deserialize, Serialize};
use std::fs::{File, Metadata};
use std::time::Duration;
use std::time::UNIX_EPOCH;

const TRANSFER_TIMEOUT: Duration = Duration::from_secs(600);
const DEFAULT_CACHE_TTL_SECS: u64 = 3;

pub fn cache_ttl() -> Duration {
    let secs = std::env::var("RFS_CACHE_TTL")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_CACHE_TTL_SECS);
    Duration::from_secs(secs)
}

#[derive(Serialize)]
struct RenameRequest<'a> {
    from: &'a str,
    to: &'a str,
}

fn enc(path: &str) -> String {
    path.trim_matches('/')
        .split('/')
        .map(|seg| {
            seg.bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        (b as char).to_string()
                    }
                    _ => format!("%{b:02X}"),
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn errno_of(status: StatusCode) -> libc::c_int {
    match status {
        StatusCode::NOT_FOUND => libc::ENOENT,
        StatusCode::BAD_REQUEST => libc::EINVAL,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => libc::EACCES,
        StatusCode::CONFLICT => libc::EEXIST,
        StatusCode::RANGE_NOT_SATISFIABLE => libc::ERANGE,
        StatusCode::PAYLOAD_TOO_LARGE => libc::EFBIG,
        StatusCode::INSUFFICIENT_STORAGE => libc::ENOSPC,
        StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED => libc::ENOSYS,
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => libc::ETIMEDOUT,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => libc::EAGAIN,
        _ => libc::EIO,
    }
}

fn net_err(e: reqwest::Error) -> libc::c_int {
    eprintln!("remote-fs: Network error: {e}");
    if e.is_timeout() {
        libc::ETIMEDOUT
    } else {
        libc::EIO
    }
}

fn check(response: Response) -> Result<Response, libc::c_int> {
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(errno_of(response.status()))
    }
}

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

pub struct APIClient {
    base_url: String,
    http_server: Client,
}

impl APIClient {
    pub fn new(base_url: &str) -> Self {
        let http_server = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .expect("Impossible to create a ClientHttp");
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            http_server,
        }
    }

    fn url(&self, kind: &str, path: &str) -> String {
        let p = enc(path);
        if p.is_empty() {
            format!("{}/{}", self.base_url, kind)
        } else {
            format!("{}/{}/{}", self.base_url, kind, p)
        }
    }

    pub fn list(&self, path: &str) -> Result<Vec<Entry>, libc::c_int> {
        let response = self
            .http_server
            .get(self.url("list", path))
            .send()
            .map_err(net_err)?;
        check(response)?.json::<Vec<Entry>>().map_err(|e| {
            eprintln!("remote-fs: JSON di /list non valido: {e}");
            libc::EIO
        })
    }

    pub fn stat(&self, path: &str) -> Result<Entry, libc::c_int> {
        if path.is_empty() {
            return Ok(Entry {
                name: String::new(),
                kind: EntryKind::Dir,
                size: 0,
                mtime: 0,
            });
        }
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        self.list(parent)?
            .into_iter()
            .find(|e| e.name == name)
            .ok_or(libc::ENOENT)
    }

    pub fn read_all(&self, path: &str, out: &mut File) -> Result<(), libc::c_int> {
        let response = self
            .http_server
            .get(self.url("files", path))
            .timeout(TRANSFER_TIMEOUT)
            .send()
            .map_err(net_err)?;
        check(response)?.copy_to(out).map_err(net_err)?;
        Ok(())
    }

    pub fn read_range(&self, path: &str, offset: u64, len: u32) -> Result<Vec<u8>, libc::c_int> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let end = offset.saturating_add(u64::from(len) - 1);
        let response = self
            .http_server
            .get(self.url("files", path))
            .header(reqwest::header::RANGE, format!("bytes={offset}-{end}"))
            .send()
            .map_err(|_| libc::EIO)?;

        match response.status() {
            StatusCode::RANGE_NOT_SATISFIABLE => Ok(Vec::new()),
            StatusCode::PARTIAL_CONTENT => Ok(response.bytes().map_err(|_| libc::EIO)?.to_vec()),
            _ => {
                let all = check(response)?.bytes().map_err(|_| libc::EIO)?;
                let start = (offset as usize).min(all.len());
                let stop = start.saturating_add(len as usize).min(all.len());
                Ok(all[start..stop].to_vec())
            }
        }
    }

    pub fn read_to_vec(&self, path: &str) -> Result<Vec<u8>, libc::c_int> {
        let response = self
            .http_server
            .get(self.url("files", path))
            .timeout(TRANSFER_TIMEOUT)
            .send()
            .map_err(net_err)?;
        Ok(check(response)?.bytes().map_err(net_err)?.to_vec())
    }

    pub fn put(&self, path: &str, file: File) -> Result<(), libc::c_int> {
        let response = self
            .http_server
            .put(self.url("files", path))
            .timeout(TRANSFER_TIMEOUT)
            .body(file)
            .send()
            .map_err(net_err)?;
        if response.status() == StatusCode::CONFLICT {
            return Err(libc::EISDIR);
        }
        check(response).map(drop)
    }
    pub fn delete(&self, path: &str) -> Result<(), libc::c_int> {
        let response = self
            .http_server
            .delete(self.url("files", path))
            .send()
            .map_err(net_err)?;
        if response.status() == StatusCode::CONFLICT {
            return Err(libc::ENOTEMPTY);
        }
        check(response).map(drop)
    }
    pub fn mkdir(&self, path: &str) -> Result<(), libc::c_int> {
        let response = self
            .http_server
            .post(self.url("mkdir", path))
            .send()
            .map_err(net_err)?;
        check(response).map(drop)
    }
    pub fn rename(&self, from: &str, to: &str) -> Result<(), libc::c_int> {
        let response = self
            .http_server
            .post(format!("{}/rename", self.base_url))
            .json(&RenameRequest { from, to })
            .send()
            .map_err(net_err)?;
        check(response).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_segments() {
        assert_eq!(enc(""), "");
        assert_eq!(enc("/a b/c#d"), "a%20b/c%23d");
        assert_eq!(enc("città/è.txt"), "citt%C3%A0/%C3%A8.txt");
    }

    #[test]
    fn maps_status_codes() {
        assert_eq!(errno_of(StatusCode::NOT_FOUND), libc::ENOENT);
        assert_eq!(errno_of(StatusCode::CONFLICT), libc::EEXIST);
    }

    #[test]
    fn maps_more_status_codes() {
        assert_eq!(errno_of(StatusCode::PAYLOAD_TOO_LARGE), libc::EFBIG);
        assert_eq!(errno_of(StatusCode::INSUFFICIENT_STORAGE), libc::ENOSPC);
        assert_eq!(errno_of(StatusCode::GATEWAY_TIMEOUT), libc::ETIMEDOUT);
        assert_eq!(errno_of(StatusCode::SERVICE_UNAVAILABLE), libc::EAGAIN);
        assert_eq!(errno_of(StatusCode::INTERNAL_SERVER_ERROR), libc::EIO);
    }
}
