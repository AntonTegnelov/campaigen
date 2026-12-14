//! Organisations, users and memberships.

use serde::Serialize;
use sqlx::PgPool;
use ts_rs::TS;
use uuid::Uuid;

/// A lower-cased, trimmed email address. Constructed only through
/// [`Email::parse`], so every value has passed validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email(String);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not an email address: {0:?}")]
pub struct InvalidEmail(pub String);

impl Email {
    pub fn parse(raw: &str) -> Result<Self, InvalidEmail> {
        let normalised = raw.trim().to_lowercase();
        match normalised.split_once('@') {
            Some((local, domain)) if !local.is_empty() && !domain.is_empty() => {
                Ok(Self(normalised))
            }
            _ => Err(InvalidEmail(raw.to_owned())),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Organisation {
    pub id: Uuid,
    pub name: String,
}

/// A user taking part in an organisation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Member {
    pub user_id: Uuid,
    pub email: String,
}

#[derive(Debug, thiserror::Error)]
pub enum AccountsError {
    #[error("no organisation named {0:?}")]
    UnknownOrganisation(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

pub async fn create_organisation(db: &PgPool, name: &str) -> Result<Organisation, sqlx::Error> {
    sqlx::query_as!(
        Organisation,
        "insert into organisations (name) values ($1) returning id, name",
        name.trim()
    )
    .fetch_one(db)
    .await
}

/// Makes the person with `email` a member of the named organisation, creating
/// their user record if this is their first membership. Adding an existing
/// member again changes nothing.
pub async fn add_member(
    db: &PgPool,
    organisation_name: &str,
    email: &Email,
) -> Result<(), AccountsError> {
    let mut tx = db.begin().await?;
    let organisation_id = sqlx::query_scalar!(
        "select id from organisations where name = $1",
        organisation_name.trim()
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AccountsError::UnknownOrganisation(organisation_name.to_owned()))?;
    let user_id = sqlx::query_scalar!(
        "insert into users (email) values ($1)
         on conflict (email) do update set email = excluded.email
         returning id",
        email.as_str()
    )
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query!(
        "insert into memberships (organisation_id, user_id) values ($1, $2)
         on conflict do nothing",
        organisation_id,
        user_id
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The organisations `user_id` belongs to, ordered by name.
pub async fn organisations_of(
    db: &PgPool,
    user_id: Uuid,
) -> Result<Vec<Organisation>, sqlx::Error> {
    sqlx::query_as!(
        Organisation,
        "select o.id, o.name from organisations o
         join memberships m on m.organisation_id = o.id
         where m.user_id = $1
         order by o.name",
        user_id
    )
    .fetch_all(db)
    .await
}

/// The members of an organisation, ordered by email.
pub async fn members(db: &PgPool, organisation_id: Uuid) -> Result<Vec<Member>, sqlx::Error> {
    sqlx::query_as!(
        Member,
        "select u.id as user_id, u.email from users u
         join memberships m on m.user_id = u.id
         where m.organisation_id = $1
         order by u.email",
        organisation_id
    )
    .fetch_all(db)
    .await
}

pub async fn is_member(
    db: &PgPool,
    user_id: Uuid,
    organisation_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let found = sqlx::query_scalar!(
        "select exists (select 1 from memberships
                        where user_id = $1 and organisation_id = $2)",
        user_id,
        organisation_id
    )
    .fetch_one(db)
    .await?;
    Ok(found == Some(true))
}

pub async fn email_of(db: &PgPool, user_id: Uuid) -> Result<String, sqlx::Error> {
    sqlx::query_scalar!("select email from users where id = $1", user_id)
        .fetch_one(db)
        .await
}

/// The user a verified identity signs in as, or `None` when the identity has
/// no access. On a user's first sign-in their provider subject is bound to
/// the record created for their email; afterwards only that subject matches,
/// so a different account that later claims the same email gets nothing.
/// A user without any membership has no access.
pub async fn user_for_identity(
    db: &PgPool,
    subject: &str,
    email: &Email,
) -> Result<Option<Uuid>, sqlx::Error> {
    let user_id = sqlx::query_scalar!(
        "with bound as (select id from users where google_subject = $1),
              newly_bound as (
                  update users set google_subject = $1
                  where email = $2 and google_subject is null
                    and not exists (select 1 from bound)
                  returning id)
         select id as \"id!\" from bound union all select id from newly_bound",
        subject,
        email.as_str()
    )
    .fetch_optional(db)
    .await?;
    let Some(user_id) = user_id else {
        return Ok(None);
    };
    let is_member = sqlx::query_scalar!(
        "select exists (select 1 from memberships where user_id = $1) as \"is_member!\"",
        user_id
    )
    .fetch_one(db)
    .await?;
    Ok(is_member.then_some(user_id))
}
