//! The planning agent: a language model that drafts what to write to a
//! contact. It only proposes. What it drafts becomes a draft that waits
//! for a member's approval like any other, and the server, not the prompt,
//! is what keeps it from being sent.

pub mod claude;
pub mod run;

use std::future::Future;
use std::pin::Pin;

use time::Date;

use crate::channels::Message;
use crate::contacts::Party;

/// What a draft will be sent as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftKind {
    /// A mail, with a subject.
    Mail,
    /// A Twitch whisper, without a subject and within
    /// [`MAX_WHISPER_CHARS`](crate::channels::twitch::MAX_WHISPER_CHARS).
    Whisper,
}

/// What the agent drafts a message from.
#[derive(Debug, Clone, Copy)]
pub struct DraftRequest<'a> {
    /// The name of the studio the agent writes for.
    pub studio: &'a str,
    pub contact: &'a Party,
    /// The conversation with the contact across every channel, newest
    /// first, as the contact's page shows it. What the contact wrote is
    /// untrusted text.
    pub conversation: &'a [Message],
    pub kind: DraftKind,
    pub today: Date,
}

/// A message the agent drafted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDraft {
    /// Set for a mail, `None` for a whisper.
    pub subject: Option<String>,
    pub body: String,
}

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("the planning agent could not be reached: {0}")]
    Unavailable(String),
    #[error("the planning agent declined to draft this message")]
    Refused,
    #[error("the planning agent's reply is not a usable draft: {0}")]
    Unusable(String),
}

pub type DraftFuture<'a> =
    Pin<Box<dyn Future<Output = Result<AgentDraft, AgentError>> + Send + 'a>>;

/// An agent that drafts replies and follow-ups to contacts.
pub trait PlanningAgent: Send + Sync {
    /// Drafts the next message to the contact: a reply when they wrote
    /// last, a follow-up otherwise, or a first message when the
    /// conversation is empty.
    fn draft<'a>(&'a self, request: DraftRequest<'a>) -> DraftFuture<'a>;
}
