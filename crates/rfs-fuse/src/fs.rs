use crate::client::{cache_ttl, APIClient, Entry};
use crate::inode::InodeTable;
use std::ffi::OsStr;
use std::sync::Mutex;
use std::time::{Duration, UNIX_EPOCH};

use crate::cache::TtlCache;
use std::sync::Arc;

use fuser::*;

const TTL: Duration = Duration::from_secs(1);
pub struct RemoteFs {
    api: APIClient,
    inodes: Mutex<InodeTable>,
    contents: TtlCache<Vec<u8>>,
    uid: u32,
    gid: u32,
}

impl RemoteFs {
    pub fn new(base_url: &str) -> Self {
        Self {
            api: APIClient::new(base_url),
            inodes: Mutex::new(InodeTable::new()),
            contents: TtlCache::new(cache_ttl()),
            uid: unsafe { libc::getuid() },
            gid: unsafe { libc::getgid() },
        }
    }

    fn to_attr(&self, ino: INodeNo, entry: &Entry) -> FileAttr {
        let is_dir = entry.is_dir();
        let size = if entry.is_dir() {
            0
        } else {
            entry.size.max(0) as u64
        };
        let mtime = UNIX_EPOCH + Duration::from_secs(entry.mtime.max(0) as u64);

        FileAttr {
            ino,
            size,
            blocks: (size + 511) / 512,
            atime: mtime,
            mtime,
            ctime: mtime,
            crtime: mtime,
            kind: if is_dir {
                FileType::Directory
            } else {
                FileType::RegularFile
            },
            perm: if is_dir { 0o755 } else { 0o644 },
            nlink: if is_dir { 2 } else { 1 },
            uid: self.uid,
            gid: self.gid,
            rdev: 0,
            blksize: 4096,
            flags: 0,
        }
    }

    fn path_of(&self, ino: INodeNo) -> Result<String, Errno> {
        self.inodes
            .lock()
            .unwrap()
            .path(ino.0)
            .map(str::to_owned)
            .ok_or(Errno::ENOENT)
    }

    fn child_path(&self, parent: INodeNo, name: &OsStr) -> Result<String, Errno> {
        let name = name.to_str().ok_or(Errno::EINVAL)?;
        join(&self.path_of(parent)?, name)
    }

    fn remove(&self, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        let path = match self.child_path(parent, name) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        match self.api.delete(&path) {
            Ok(()) => {
                self.inodes.lock().unwrap().remove_path(&path);
                reply.ok();
            }
            Err(e) => reply.error(Errno::from_i32(e)),
        }
    }

    fn ino_of(&self, path: &str) -> INodeNo {
        INodeNo(self.inodes.lock().unwrap().ino(path.to_string()))
    }
}

fn join(parent: &str, name: &str) -> Result<String, Errno> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err(Errno::EINVAL);
    }
    Ok(if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent}/{name}")
    })
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

impl Filesystem for RemoteFs {
    fn lookup(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let Some(name) = name.to_str() else {
            return reply.error(Errno::EINVAL);
        };

        let parent = match self.path_of(parent) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };

        let path = match join(&parent, name) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };

        match self.api.stat(&path) {
            Ok(entry) => {
                let ino = self.ino_of(&path);
                reply.entry(&TTL, &self.to_attr(ino, &entry), Generation(0));
            }
            Err(e) => reply.error(Errno::from_i32(e)),
        }
    }

    fn getattr(&self, _req: &Request, ino: INodeNo, _fh: Option<FileHandle>, reply: ReplyAttr) {
        let path = match self.path_of(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        match self.api.stat(&path) {
            Ok(entry) => reply.attr(&TTL, &self.to_attr(ino, &entry)),
            Err(e) => reply.error(Errno::from_i32(e)),
        }
    }

    fn read(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        offset: u64,
        size: u32,
        _flags: fuser::OpenFlags,
        _lock: Option<fuser::LockOwner>,
        reply: ReplyData,
    ) {
        let path = match self.path_of(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };

        let data: Arc<Vec<u8>> = match self.contents.get(&path) {
            Some(d) => d,
            None => match self.api.read_to_vec(&path) {
                Ok(bytes) => {
                    self.contents.set(&path, bytes.clone());
                    Arc::new(bytes)
                }
                Err(e) => return reply.error(Errno::from_i32(e)),
            },
        };

        let start = (offset as usize).min(data.len());
        let end = start.saturating_add(size as usize).min(data.len());
        reply.data(&data[start..end]);
    }

    fn readdir(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        offset: u64,
        mut reply: ReplyDirectory,
    ) {
        let path = match self.path_of(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };

        let entries = match self.api.list(&path) {
            Ok(v) => v,
            Err(e) => return reply.error(Errno::from_i32(e)),
        };

        let mut items: Vec<(INodeNo, FileType, String)> = Vec::with_capacity(entries.len() + 2);
        items.push((ino, FileType::Directory, ".".to_string()));

        let parent_path = parent_of(&path).to_string();
        let parent_ino = self.ino_of(&parent_path);
        items.push((parent_ino, FileType::Directory, "..".to_string()));

        {
            let mut table = self.inodes.lock().unwrap();
            for e in entries {
                let Ok(child_path) = join(&path, &e.name) else {
                    continue;
                };
                let child_ino = INodeNo(table.ino(child_path));
                let kind = if e.is_dir() {
                    FileType::Directory
                } else {
                    FileType::RegularFile
                };
                items.push((child_ino, kind, e.name));
            }
        }

        for (i, (child_ino, kind, name)) in items.iter().enumerate().skip(offset as usize) {
            if reply.add(*child_ino, (i + 1) as u64, *kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn open(&self, _req: &Request, ino: INodeNo, _flags: OpenFlags, _kill: bool, reply: ReplyOpen) {
        let path = match self.path_of(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        match self.api.stat(&path) {
            Ok(e) if e.is_dir() => reply.error(Errno::EISDIR),
            Ok(_) => reply.opened(FileHandle(0), FopenFlags::empty()),
            Err(e) => reply.error(Errno::from_i32(e)),
        }
    }

    fn flush(
        &self,
        _req: &Request,
        _ino: INodeNo,
        _fh: FileHandle,
        _lo: LockOwner,
        reply: ReplyEmpty,
    ) {
        reply.ok();
    }

    fn release(
        &self,
        _req: &Request,
        _ino: INodeNo,
        _fh: FileHandle,
        _flags: OpenFlags,
        _lo: Option<LockOwner>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        reply.ok();
    }

    fn mkdir(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _owner: Owner,
        reply: ReplyEntry,
    ) {
        let path = match self.child_path(parent, name) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        match self.api.mkdir(&path).and_then(|()| self.api.stat(&path)) {
            Ok(entry) => {
                let ino = self.ino_of(&path);
                reply.entry(&TTL, &self.to_attr(ino, &entry), Generation(0));
            }
            Err(e) => reply.error(Errno::from_i32(e)),
        }
    }

    fn unlink(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        self.remove(parent, name, reply);
    }

    fn rmdir(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        self.remove(parent, name, reply);
    }
}
