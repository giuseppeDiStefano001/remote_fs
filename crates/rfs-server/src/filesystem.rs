use std::{
    io,
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

use futures_util::StreamExt;
use tokio::{
    fs::{self, File, OpenOptions},
    io::AsyncWriteExt,
};

use crate::model::Entry;

#[derive(Clone)]
pub struct FileSystem {
    root: PathBuf,
}

#[derive(Debug)]
pub enum FsError {
    BadRequest,
    NotFound,
    Forbidden,
    Conflict,
    Internal,
}

impl FileSystem {
    pub async fn new(root: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&root).await?;
        let root = fs::canonicalize(root).await?;
        Ok(Self { root })
    }

    pub async fn list(&self, requested: &str) -> Result<Vec<Entry>, FsError> {
        let relative = relative_path(requested, true)?;
        let directory = self.resolve_existing(&relative).await?;
        let metadata = fs::metadata(&directory).await.map_err(map_io_error)?;
        if !metadata.is_dir() {
            return Err(FsError::NotFound);
        }

        let mut entries = fs::read_dir(directory).await.map_err(map_io_error)?;
        let mut result = Vec::new();
        while let Some(entry) = entries.next_entry().await.map_err(map_io_error)? {
            if entry.file_type().await.map_err(map_io_error)?.is_symlink() {
                continue;
            }
            let metadata = fs::symlink_metadata(entry.path())
                .await
                .map_err(map_io_error)?;
            let modified = metadata
                .modified()
                .map_err(map_io_error)?
                .duration_since(UNIX_EPOCH)
                .map_err(|_| FsError::Internal)?
                .as_secs();
            result.push(Entry {
                name: entry.file_name().to_string_lossy().into_owned(),
                kind: if metadata.is_dir() { "dir" } else { "file" },
                size: if metadata.is_file() {
                    metadata.len()
                } else {
                    0
                },
                mtime: i64::try_from(modified).map_err(|_| FsError::Internal)?,
            });
        }
        result.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(result)
    }

    pub async fn open_file(&self, requested: &str) -> Result<File, FsError> {
        let relative = relative_path(requested, false)?;
        let file_path = self.resolve_existing(&relative).await?;
        if !fs::metadata(&file_path)
            .await
            .map_err(map_io_error)?
            .is_file()
        {
            return Err(FsError::NotFound);
        }
        File::open(file_path).await.map_err(map_io_error)
    }

    pub async fn write_file<S, B, E>(&self, requested: &str, chunks: S) -> Result<(), FsError>
    where
        S: futures_util::Stream<Item = Result<B, E>>,
        B: AsRef<[u8]>,
    {
        let relative = relative_path(requested, false)?;
        let parent = relative.parent().unwrap_or_else(|| Path::new(""));
        let parent = self.resolve_existing(parent).await?;
        if !fs::metadata(&parent).await.map_err(map_io_error)?.is_dir() {
            return Err(FsError::NotFound);
        }
        let name = relative.file_name().ok_or(FsError::BadRequest)?;
        let target = match fs::symlink_metadata(parent.join(name)).await {
            Ok(_) => {
                let resolved = self.resolve_existing(&relative).await?;
                if !fs::metadata(&resolved)
                    .await
                    .map_err(map_io_error)?
                    .is_file()
                {
                    return Err(FsError::Conflict);
                }
                resolved
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => parent.join(name),
            Err(error) => return Err(map_io_error(error)),
        };

        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&target)
            .await
            .map_err(map_io_error)?;
        let mut chunks = Box::pin(chunks);
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|_| FsError::BadRequest)?;
            file.write_all(chunk.as_ref()).await.map_err(map_io_error)?;
        }
        file.flush().await.map_err(map_io_error)
    }

    pub async fn make_directory(&self, requested: &str) -> Result<(), FsError> {
        let relative = relative_path(requested, false)?;
        let parent = relative.parent().unwrap_or_else(|| Path::new(""));
        let parent = self.resolve_existing(parent).await?;
        if !fs::metadata(&parent).await.map_err(map_io_error)?.is_dir() {
            return Err(FsError::NotFound);
        }
        let name = relative.file_name().ok_or(FsError::BadRequest)?;
        fs::create_dir(parent.join(name)).await.map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                FsError::Conflict
            } else {
                map_io_error(error)
            }
        })
    }

    pub async fn delete(&self, requested: &str) -> Result<(), FsError> {
        let relative = relative_path(requested, false)?;
        self.resolve_existing(&relative).await?;
        let target = self.root.join(&relative);
        let metadata = fs::symlink_metadata(&target).await.map_err(map_io_error)?;
        if metadata.is_dir() {
            fs::remove_dir(&target).await.map_err(map_io_error)
        } else {
            fs::remove_file(&target).await.map_err(map_io_error)
        }
    }

    async fn resolve_existing(&self, relative: &Path) -> Result<PathBuf, FsError> {
        let resolved = fs::canonicalize(self.root.join(relative))
            .await
            .map_err(map_io_error)?;
        if resolved.starts_with(&self.root) {
            Ok(resolved)
        } else {
            Err(FsError::Forbidden)
        }
    }
}

fn relative_path(input: &str, allow_root: bool) -> Result<PathBuf, FsError> {
    let mut path = PathBuf::new();
    for component in Path::new(input).components() {
        match component {
            Component::Normal(part) => path.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(FsError::BadRequest);
            }
        }
    }
    if path.as_os_str().is_empty() && !allow_root {
        return Err(FsError::BadRequest);
    }
    Ok(path)
}

fn map_io_error(error: io::Error) -> FsError {
    match error.kind() {
        io::ErrorKind::NotFound => FsError::NotFound,
        io::ErrorKind::PermissionDenied => FsError::Forbidden,
        io::ErrorKind::AlreadyExists => FsError::Conflict,
        io::ErrorKind::InvalidInput => FsError::BadRequest,
        _ => FsError::Internal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_paths_that_escape_or_are_absolute() {
        assert!(matches!(
            relative_path("../outside", false),
            Err(FsError::BadRequest)
        ));
        assert!(matches!(
            relative_path("/outside", false),
            Err(FsError::BadRequest)
        ));
    }

    #[test]
    fn permits_nested_paths_and_root_listing() {
        assert_eq!(
            relative_path("folder/file.txt", false).unwrap(),
            PathBuf::from("folder/file.txt")
        );
        assert_eq!(relative_path("", true).unwrap(), PathBuf::new());
        assert!(matches!(relative_path("", false), Err(FsError::BadRequest)));
    }
}
