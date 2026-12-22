//! The object store files are kept in, such as the clips that keep a
//! deliverable's evidence after Twitch deletes the past broadcast. Keys are
//! made by the server, never taken from a request.

pub mod local;

use std::future::Future;
use std::path::Path;
use std::pin::Pin;

use tokio::io::AsyncRead;

#[derive(Debug, thiserror::Error)]
#[error("object store: {0}")]
pub struct StoreError(#[from] pub std::io::Error);

pub type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, StoreError>> + Send + 'a>>;

/// What a key holds, to be read once.
pub struct Object {
    pub size_bytes: u64,
    pub body: Pin<Box<dyn AsyncRead + Send>>,
}

pub trait ObjectStore: Send + Sync {
    /// Keeps a copy of the file at `file` under `key`, in place of what the
    /// key held.
    fn put<'a>(&'a self, key: &'a str, file: &'a Path) -> StoreFuture<'a, ()>;

    /// What `key` holds.
    fn get<'a>(&'a self, key: &'a str) -> StoreFuture<'a, Object>;

    /// Forgets `key` and what it held; a key that holds nothing is left
    /// alone.
    fn delete<'a>(&'a self, key: &'a str) -> StoreFuture<'a, ()>;
}
