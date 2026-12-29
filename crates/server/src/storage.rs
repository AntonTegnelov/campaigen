//! The object store files are kept in, such as the clips that keep a
//! deliverable's evidence after Twitch deletes the past broadcast. Keys are
//! made by the server, never taken from a request.

pub mod local;

use std::future::Future;
use std::path::Path;
use std::pin::Pin;

use tokio::io::{AsyncRead, AsyncReadExt};

#[derive(Debug, thiserror::Error)]
#[error("object store: {0}")]
pub struct StoreError(#[from] pub std::io::Error);

pub type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, StoreError>> + Send + 'a>>;

/// Which bytes of an object are wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Whole,
    /// From one byte to another, that one included, or to the end.
    From(u64, Option<u64>),
    /// As many bytes at the end.
    Last(u64),
}

impl Part {
    /// Where the part starts in an object of `size` bytes and how long it
    /// is: at its end, and nothing, when it lies outside.
    #[must_use]
    pub fn within(self, size: u64) -> (u64, u64) {
        let (from, to) = match self {
            Self::Whole => (0, size),
            Self::From(first, last) => (
                first,
                last.map_or(size, |last| size.min(last.saturating_add(1))),
            ),
            Self::Last(count) => (size.saturating_sub(count), size),
        };
        let from = from.min(size);
        (from, to.saturating_sub(from))
    }
}

/// A part of what a key holds, to be read once.
pub struct Object {
    /// Of the whole object.
    pub size_bytes: u64,
    /// Where the part starts, and how long it is.
    pub from: u64,
    pub length: u64,
    pub body: Pin<Box<dyn AsyncRead + Send>>,
}

impl Object {
    /// A part of `bytes`, which are kept elsewhere than in the store.
    #[must_use]
    pub fn of(bytes: Vec<u8>, part: Part) -> Self {
        let size_bytes = bytes.len() as u64;
        let (from, length) = part.within(size_bytes);
        let mut body = std::io::Cursor::new(bytes);
        body.set_position(from);
        Self {
            size_bytes,
            from,
            length,
            body: Box::pin(body.take(length)),
        }
    }
}

pub trait ObjectStore: Send + Sync {
    /// Keeps a copy of the file at `file` under `key`, in place of what the
    /// key held.
    fn put<'a>(&'a self, key: &'a str, file: &'a Path) -> StoreFuture<'a, ()>;

    /// A part of what `key` holds.
    fn get<'a>(&'a self, key: &'a str, part: Part) -> StoreFuture<'a, Object>;

    /// Forgets `key` and what it held; a key that holds nothing is left
    /// alone.
    fn delete<'a>(&'a self, key: &'a str) -> StoreFuture<'a, ()>;
}

#[cfg(test)]
mod tests {
    use super::Part;

    #[test]
    fn a_part_never_reaches_past_the_object() {
        for (part, within) in [
            (Part::Whole, (0, 100)),
            (Part::From(0, Some(1)), (0, 2)),
            (Part::From(90, None), (90, 10)),
            (Part::From(90, Some(500)), (90, 10)),
            (Part::From(90, Some(u64::MAX)), (90, 10)),
            (Part::From(100, None), (100, 0)),
            (Part::From(u64::MAX, None), (100, 0)),
            (Part::Last(30), (70, 30)),
            (Part::Last(500), (0, 100)),
        ] {
            assert_eq!(part.within(100), within, "{part:?}");
        }
    }
}
