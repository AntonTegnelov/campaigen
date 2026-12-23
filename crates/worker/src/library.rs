//! Where the registered videos are on this computer. The server never
//! learns this.

use std::collections::BTreeMap;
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
pub struct Library {
    folder: PathBuf,
    file: PathBuf,
}

#[derive(Default, Serialize, Deserialize)]
struct Listed {
    videos: BTreeMap<Uuid, PathBuf>,
}

impl Library {
    #[must_use]
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_owned(),
            file: folder.join("videos.json"),
        }
    }

    /// Remembers where a video is, in place of where it was.
    ///
    /// # Errors
    ///
    /// When the list cannot be read or written.
    pub fn remember(&self, source_id: Uuid, path: PathBuf) -> Result<(), LibraryError> {
        let mut listed = self.read()?;
        listed.videos.insert(source_id, path);
        let text = serde_json::to_vec_pretty(&listed).map_err(|error| self.failed(&error))?;
        std::fs::create_dir_all(&self.folder).map_err(|error| self.failed(&error))?;
        // Written beside its place and renamed into it, so a list cut short
        // never replaces a whole one.
        let partial = self.file.with_extension("partial");
        std::fs::write(&partial, text).map_err(|error| self.failed(&error))?;
        std::fs::rename(&partial, &self.file).map_err(|error| self.failed(&error))
    }

    /// Where a video is, if this computer has registered it.
    ///
    /// # Errors
    ///
    /// When the list cannot be read.
    pub fn find(&self, source_id: Uuid) -> Result<Option<PathBuf>, LibraryError> {
        Ok(self.read()?.videos.remove(&source_id))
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
