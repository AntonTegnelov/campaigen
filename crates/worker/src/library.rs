//! Where the registered videos are on this computer. The server never
//! learns this.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
#[error("the worker's list of videos, {path}: {reason}")]
pub struct LibraryError {
    path: PathBuf,
    reason: String,
}

/// The list, in a file in the worker's own folder.
#[derive(Clone)]
pub struct Library {
    folder: PathBuf,
    file: PathBuf,
}

#[derive(Default, Serialize, Deserialize)]
struct Listed {
    videos: BTreeMap<Uuid, String>,
}

/// The list while one process changes it; others wait until it is dropped.
pub struct OpenLibrary<'a> {
    library: &'a Library,
    listed: Listed,
    _lock: File,
}

impl Library {
    #[must_use]
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_owned(),
            file: folder.join("videos.json"),
        }
    }

    /// Opens the list to change it, once no other process does.
    ///
    /// # Errors
    ///
    /// When the list cannot be read, or its folder not written to.
    pub fn open(&self) -> Result<OpenLibrary<'_>, LibraryError> {
        std::fs::create_dir_all(&self.folder).map_err(|error| self.failed(&error))?;
        let lock = File::create(self.folder.join("videos.lock"))
            .and_then(|lock| lock.lock().map(|()| lock))
            .map_err(|error| self.failed(&error))?;
        Ok(OpenLibrary {
            library: self,
            listed: self.read()?,
            _lock: lock,
        })
    }

    /// Where a video is, if this computer has registered it. Waits while
    /// another process changes the list: the server may ask for work on a
    /// video before the process that adds it has written where it is.
    ///
    /// # Errors
    ///
    /// When the list cannot be read, or its folder not written to.
    pub fn find(&self, source_id: Uuid) -> Result<Option<PathBuf>, LibraryError> {
        let mut open = self.open()?;
        Ok(open.listed.videos.remove(&source_id).map(PathBuf::from))
    }

    fn read(&self) -> Result<Listed, LibraryError> {
        match std::fs::read(&self.file) {
            Ok(text) => serde_json::from_slice(&text).map_err(|error| self.failed(&error)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Listed::default()),
            Err(error) => Err(self.failed(&error)),
        }
    }

    fn failed(&self, error: &dyn std::fmt::Display) -> LibraryError {
        LibraryError {
            path: self.file.clone(),
            reason: error.to_string(),
        }
    }
}

impl OpenLibrary<'_> {
    /// Remembers where a video is, in place of where it was.
    ///
    /// # Errors
    ///
    /// When the list cannot be written.
    pub fn remember(mut self, source_id: Uuid, path: &str) -> Result<(), LibraryError> {
        self.listed.videos.insert(source_id, path.to_owned());
        self.write()
    }

    /// Forgets the videos in `folder` that are not among `known`, and returns
    /// where they were.
    ///
    /// # Errors
    ///
    /// When the list cannot be written.
    pub fn forget_others(
        mut self,
        folder: &Path,
        known: &[Uuid],
    ) -> Result<Vec<PathBuf>, LibraryError> {
        let is_gone =
            |id: &Uuid, path: &str| !known.contains(id) && Path::new(path).starts_with(folder);
        let gone: Vec<PathBuf> = self
            .listed
            .videos
            .iter()
            .filter(|(id, path)| is_gone(id, path))
            .map(|(_, path)| PathBuf::from(path))
            .collect();
        self.listed.videos.retain(|id, path| !is_gone(id, path));
        self.write()?;
        Ok(gone)
    }

    fn write(self) -> Result<(), LibraryError> {
        let library = self.library;
        let text =
            serde_json::to_vec_pretty(&self.listed).map_err(|error| library.failed(&error))?;
        // Written beside its place and renamed into it, so a list cut short
        // never replaces a whole one.
        let partial = library.file.with_extension("partial");
        std::fs::write(&partial, text)
            .and_then(|()| std::fs::rename(&partial, &library.file))
            .map_err(|error| library.failed(&error))
    }
}
