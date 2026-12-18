//! Helpers for reading database errors.

use sqlx::error::ErrorKind;

/// Whether `error` is the database refusing a write for breaking a
/// constraint of this kind.
pub(crate) fn violates(error: &sqlx::Error, kind: &ErrorKind) -> bool {
    error
        .as_database_error()
        .is_some_and(|database_error| database_error.kind() == *kind)
}
