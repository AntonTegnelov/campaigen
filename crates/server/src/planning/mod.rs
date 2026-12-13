//! The planning hierarchy below an organisation: brands and their campaigns.
//! Every function takes the organisation it works in, and an id from another
//! organisation behaves exactly like an id that does not exist.

pub mod brands;
pub mod campaigns;

use sqlx::error::ErrorKind;

#[derive(Debug, thiserror::Error)]
pub enum PlanningError {
    #[error("not found")]
    NotFound,
    #[error("a brand with that name already exists")]
    BrandNameTaken,
    #[error("the brand still has campaigns")]
    BrandHasCampaigns,
    #[error(transparent)]
    InvalidTiming(#[from] campaigns::TimingOutOfRange),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

fn violates(error: &sqlx::Error, kind: &ErrorKind) -> bool {
    error
        .as_database_error()
        .is_some_and(|database_error| database_error.kind() == *kind)
}
