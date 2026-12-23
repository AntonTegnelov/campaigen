//! An object store in a directory on the server's disk, where a key is a
//! path under the directory.

use std::io::{ErrorKind, SeekFrom};
use std::path::{Path, PathBuf};

use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

use super::{Object, ObjectStore, Part, StoreFuture};

pub struct LocalDirectory {
    root: PathBuf,
}

impl LocalDirectory {
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
}

impl ObjectStore for LocalDirectory {
    fn put<'a>(&'a self, key: &'a str, file: &'a Path) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            let path = self.root.join(key);
            let folder = path.parent().expect("a key names a file under the root");
            tokio::fs::create_dir_all(folder).await?;
            // Copied beside its place and renamed into it, so a reader never
            // meets half a file.
            let partial = folder.join(format!(".{}.partial", Uuid::new_v4()));
            tokio::fs::copy(file, &partial).await?;
            tokio::fs::rename(&partial, &path).await?;
            Ok(())
        })
    }

    fn get<'a>(&'a self, key: &'a str, part: Part) -> StoreFuture<'a, Object> {
        Box::pin(async move {
            let mut file = tokio::fs::File::open(self.root.join(key)).await?;
            let size_bytes = file.metadata().await?.len();
            let (from, length) = part.within(size_bytes);
            file.seek(SeekFrom::Start(from)).await?;
            Ok(Object {
                size_bytes,
                from,
                length,
                body: Box::pin(file.take(length)),
            })
        })
    }

    fn delete<'a>(&'a self, key: &'a str) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            match tokio::fs::remove_file(self.root.join(key)).await {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            }
        })
    }
}
