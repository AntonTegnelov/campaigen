use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::ads::budgets::AdBudgetError;
use crate::ads::spend::AdCampaignError;
use crate::channels::ChannelsError;
use crate::channels::connections::StartError;
use crate::channels::discord::PasteError;
use crate::channels::discord_servers::ServersError;
use crate::channels::drafts::DraftsError;
use crate::channels::whispers::WhispersError;
use crate::clips::OpenClipError;
use crate::clips::checks::ChecksError;
use crate::contacts::ContactsError;
use crate::contracts::ContractsError;
use crate::discovery::suggestions::LeadError;
use crate::discovery::{DirectoryError, DiscoveryError};
use crate::money::MoneyError;
use crate::planning::PlanningError;
use crate::storage::StoreError;
use crate::verification::ConfirmError;
use crate::video::corrections::CorrectionsError;
use crate::video::cuts::CutsError;
use crate::video::films::FilmsError;
use crate::video::guides::GuidesError;
use crate::video::jobs::ReportError;
use crate::video::moments::MomentsError;
use crate::video::narrations::NarrationsError;
use crate::video::plans::PlansError;
use crate::video::previews::PreviewsError;
use crate::video::readings::{FetchError, ReadingsError};
use crate::video::shorts::ShortsError;
use crate::video::sources::SourcesError;
use crate::video::stories::StoriesError;
use crate::video::takes::TakesError;
use crate::video::transcripts::TranscriptsError;
use crate::video::uploads::ReceiveError;
use crate::video::workers::WorkersError;

/// Errors a request handler can end with. Internal details are logged here
/// and never sent to the client.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not signed in")]
    Unauthenticated,
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Conflict(&'static str),
    #[error("{0}")]
    Invalid(String),
    /// An external service the request depends on failed.
    #[error("{0}")]
    Unavailable(String),
    #[error(transparent)]
    BadBody(#[from] JsonRejection),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let body_text;
        let (status, message) = match &self {
            Self::Unauthenticated => (StatusCode::UNAUTHORIZED, "not signed in"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not found"),
            Self::Conflict(message) => (StatusCode::CONFLICT, *message),
            Self::Invalid(message) => (StatusCode::UNPROCESSABLE_ENTITY, message.as_str()),
            Self::Unavailable(message) => (StatusCode::BAD_GATEWAY, message.as_str()),
            Self::BadBody(rejection) => {
                body_text = rejection.body_text();
                (rejection.status(), body_text.as_str())
            }
            Self::Database(error) => {
                tracing::error!(%error, "database error");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            }
            Self::Store(error) => {
                tracing::error!(%error, "object store error");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            }
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

impl From<PlanningError> for AppError {
    fn from(error: PlanningError) -> Self {
        match error {
            PlanningError::NotFound => Self::NotFound,
            PlanningError::BrandNameTaken => {
                Self::Conflict("A brand with that name already exists.")
            }
            PlanningError::InUse => Self::Conflict(
                "This cannot be deleted while it has campaigns under it, contracts, recorded spend or videos.",
            ),
            PlanningError::GroupNameTaken => {
                Self::Conflict("A group with that name already exists in the campaign.")
            }
            PlanningError::Pinned => Self::Conflict("It is pinned; unpin it to move it."),
            PlanningError::Published => {
                Self::Conflict("It is published; take that back to change or move it.")
            }
            PlanningError::ReleasedTwice => {
                Self::Conflict("The campaign releases that video on that platform already.")
            }
            PlanningError::ChangedMeanwhile => {
                Self::Conflict("It changed while you moved it. Try again.")
            }
            PlanningError::NotEveryPhaseOnce
            | PlanningError::CampaignDayWithoutCampaign
            | PlanningError::OutsideCampaignDays
            | PlanningError::NotAccepted
            | PlanningError::WithoutLength
            | PlanningError::CampaignOver
            | PlanningError::InvalidLink
            | PlanningError::NotEveryLaneCampaignOnce => Self::Invalid(error.to_string()),
            PlanningError::Database(error) => Self::Database(error),
        }
    }
}

impl From<MoneyError> for AppError {
    fn from(error: MoneyError) -> Self {
        match error {
            MoneyError::NotFound => Self::NotFound,
            MoneyError::AlreadyCorrected => {
                Self::Conflict("This entry has already been corrected.")
            }
            MoneyError::InvalidAmount(_) | MoneyError::InvalidCorrection(_) => {
                Self::Invalid(error.to_string())
            }
            MoneyError::Database(error) => Self::Database(error),
        }
    }
}

impl From<ChannelsError> for AppError {
    fn from(error: ChannelsError) -> Self {
        match error {
            ChannelsError::NotFound => Self::NotFound,
            ChannelsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<PasteError> for AppError {
    fn from(error: PasteError) -> Self {
        match error {
            PasteError::NotFound => Self::NotFound,
            PasteError::Database(error) => Self::Database(error),
            invalid => Self::Invalid(invalid.to_string()),
        }
    }
}

impl From<StartError> for AppError {
    fn from(error: StartError) -> Self {
        match error {
            StartError::NotFound => Self::NotFound,
            StartError::Database(error) => Self::Database(error),
        }
    }
}

impl From<ServersError> for AppError {
    fn from(error: ServersError) -> Self {
        match error {
            ServersError::NotFound => Self::NotFound,
            ServersError::Taken => {
                Self::Conflict("This Discord server is connected to another contact.")
            }
            ServersError::Discord(error) => {
                tracing::warn!(%error, "leaving a Discord server failed");
                Self::Unavailable(format!("The bot could not leave the server: {error}"))
            }
            ServersError::Database(error) => Self::Database(error),
        }
    }
}

impl From<WhispersError> for AppError {
    fn from(error: WhispersError) -> Self {
        match error {
            WhispersError::NotFound => Self::NotFound,
            WhispersError::NotTheContactsLogin => {
                Self::Invalid("Send to one of the contact's Twitch logins.".to_owned())
            }
            WhispersError::TooLong => Self::Invalid(error.to_string()),
            WhispersError::AlreadySent => {
                Self::Conflict("This whisper is being sent or was sent already.")
            }
            WhispersError::Twitch(error) => {
                tracing::warn!(%error, "sending a whisper failed");
                Self::Unavailable(format!("The whisper was not sent: {error}"))
            }
            WhispersError::Database(error) => Self::Database(error),
        }
    }
}

impl From<DraftsError> for AppError {
    fn from(error: DraftsError) -> Self {
        match error {
            DraftsError::NotFound => Self::NotFound,
            DraftsError::NotTheContactsAddress => {
                Self::Invalid("Send to one of the contact's email addresses.".to_owned())
            }
            DraftsError::AlreadySent => {
                Self::Conflict("This mail is being sent or was sent already.")
            }
            DraftsError::Mailbox(error) => {
                tracing::warn!(%error, "sending mail failed");
                Self::Unavailable(format!("The mail was not sent: {error}"))
            }
            DraftsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<DiscoveryError> for AppError {
    fn from(error: DiscoveryError) -> Self {
        match error {
            DiscoveryError::NotFound => Self::NotFound,
            DiscoveryError::Invalid(reason) => Self::Invalid(reason),
            DiscoveryError::Database(error) => Self::Database(error),
        }
    }
}

impl From<LeadError> for AppError {
    fn from(error: LeadError) -> Self {
        match error {
            LeadError::Discovery(error) => error.into(),
            LeadError::Contacts(error) => error.into(),
        }
    }
}

impl From<DirectoryError> for AppError {
    fn from(error: DirectoryError) -> Self {
        if let DirectoryError::Failed(detail) = &error {
            tracing::warn!(%detail, "asking Twitch's directory failed");
        }
        Self::Unavailable(match error {
            DirectoryError::Unavailable => {
                "Searching Twitch is unavailable: the server has no Twitch application.".to_owned()
            }
            DirectoryError::Failed(_) => "Twitch could not be searched; try again.".to_owned(),
        })
    }
}

impl From<ContactsError> for AppError {
    fn from(error: ContactsError) -> Self {
        match error {
            ContactsError::NotFound => Self::NotFound,
            ContactsError::IdentityTaken => {
                Self::Conflict("That address or handle is already on a contact.")
            }
            ContactsError::InUse => Self::Conflict(
                "This contact cannot be deleted while it has contracts, recorded spend or connected ad accounts.",
            ),
            ContactsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<ConfirmError> for AppError {
    fn from(error: ConfirmError) -> Self {
        match error {
            ConfirmError::NotFound => Self::NotFound,
            ConfirmError::NothingProposed => {
                Self::Conflict("The streams no longer propose anything for this deliverable.")
            }
            ConfirmError::Database(error) => Self::Database(error),
        }
    }
}

impl From<AdCampaignError> for AppError {
    fn from(error: AdCampaignError) -> Self {
        match error {
            AdCampaignError::NotFound => Self::NotFound,
            AdCampaignError::ChargedFromTooEarly => Self::Invalid(error.to_string()),
            AdCampaignError::Database(error) => Self::Database(error),
        }
    }
}

impl From<AdBudgetError> for AppError {
    fn from(error: AdBudgetError) -> Self {
        match error {
            AdBudgetError::NotFound => Self::NotFound,
            AdBudgetError::AlreadyProposed => Self::Conflict(
                "This ad campaign has a budget change waiting already; approve or delete it first.",
            ),
            AdBudgetError::AlreadyApplied => {
                Self::Conflict("This budget change is being made or was made.")
            }
            AdBudgetError::NotCharged
            | AdBudgetError::NoDailyBudget
            | AdBudgetError::InvalidAmount
            | AdBudgetError::Unchanged => Self::Invalid(error.to_string()),
            AdBudgetError::Platform(error) => {
                tracing::warn!(%error, "changing an ad budget failed");
                Self::Unavailable(error.to_string())
            }
            AdBudgetError::Database(error) => Self::Database(error),
        }
    }
}

impl From<WorkersError> for AppError {
    fn from(error: WorkersError) -> Self {
        match error {
            WorkersError::NotFound => Self::NotFound,
            WorkersError::Database(error) => Self::Database(error),
        }
    }
}

impl From<SourcesError> for AppError {
    fn from(error: SourcesError) -> Self {
        match error {
            SourcesError::NotFound => Self::NotFound,
            SourcesError::UnknownBrand { .. } | SourcesError::Invalid(_) => {
                Self::Invalid(error.to_string())
            }
            SourcesError::Database(error) => Self::Database(error),
        }
    }
}

impl From<CutsError> for AppError {
    fn from(error: CutsError) -> Self {
        match error {
            CutsError::NotFound => Self::NotFound,
            CutsError::NoTranscript | CutsError::NoFinder | CutsError::InvalidLength => {
                Self::Invalid(error.to_string())
            }
            CutsError::AlreadyWorking => Self::Conflict("Cuts are being looked for already."),
            CutsError::Decided => Self::Conflict(
                "This was approved or declined meanwhile; take that back to change it.",
            ),
            CutsError::ShortAccepted => {
                Self::Conflict("Its short was accepted; take that back first.")
            }
            CutsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<TranscriptsError> for AppError {
    fn from(error: TranscriptsError) -> Self {
        match error {
            TranscriptsError::NotFound => Self::NotFound,
            TranscriptsError::NoSound | TranscriptsError::NoWorker => {
                Self::Invalid(error.to_string())
            }
            TranscriptsError::AlreadyWorking => {
                Self::Conflict("This video is being transcribed already.")
            }
            TranscriptsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<ShortsError> for AppError {
    fn from(error: ShortsError) -> Self {
        match error {
            ShortsError::NotFound => Self::NotFound,
            ShortsError::InvalidCrop
            | ShortsError::NoTranscript
            | ShortsError::NoWorker
            | ShortsError::NoTake => Self::Invalid(error.to_string()),
            ShortsError::NotApproved => {
                Self::Conflict("Only an approved moment is rendered; it was taken back meanwhile.")
            }
            ShortsError::Planned => {
                Self::Conflict("A campaign releases this video; take the release out first.")
            }
            ShortsError::AlreadyWorking => Self::Conflict("The short is being rendered already."),
            ShortsError::Accepted => {
                Self::Conflict("The short was accepted; take that back to render another.")
            }
            ShortsError::Store(error) => Self::Store(error),
            ShortsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<ReceiveError> for AppError {
    fn from(error: ReceiveError) -> Self {
        match error {
            ReceiveError::NotAnMp4 | ReceiveError::UnknownFormat | ReceiveError::TooLarge => {
                Self::Invalid(error.to_string())
            }
            // Of use to nobody but a worker that is still there to try again.
            ReceiveError::BrokenOff(_) => Self::Unavailable(error.to_string()),
            ReceiveError::Claim(error) => error.into(),
            ReceiveError::Store(error) => Self::Store(error),
            ReceiveError::File(error) => Self::Store(StoreError(error)),
            ReceiveError::Database(error) => Self::Database(error),
        }
    }
}

impl From<GuidesError> for AppError {
    fn from(error: GuidesError) -> Self {
        match error {
            GuidesError::NotFound => Self::NotFound,
            GuidesError::NoLanguage | GuidesError::TooLong | GuidesError::NoVoice => {
                Self::Invalid(error.to_string())
            }
            GuidesError::AlreadyWorking => Self::Conflict("The script is being read already."),
            GuidesError::Database(error) => Self::Database(error),
        }
    }
}

impl From<PreviewsError> for AppError {
    fn from(error: PreviewsError) -> Self {
        match error {
            PreviewsError::NotFound => Self::NotFound,
            PreviewsError::NoWorker => Self::Invalid(error.to_string()),
            PreviewsError::AlreadyWorking => Self::Conflict("The picture is being made already."),
            PreviewsError::Store(error) => Self::Store(error),
            PreviewsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<TakesError> for AppError {
    fn from(error: TakesError) -> Self {
        match error {
            TakesError::NotFound => Self::NotFound,
            TakesError::InUse => Self::Conflict("A video is being made of this take."),
            TakesError::InvalidOffset | TakesError::Incomplete => Self::Invalid(error.to_string()),
            TakesError::Receive(error) => error.into(),
            TakesError::Store(error) => Self::Store(error),
            TakesError::Database(error) => Self::Database(error),
        }
    }
}

impl From<MomentsError> for AppError {
    fn from(error: MomentsError) -> Self {
        match error {
            MomentsError::NotFound => Self::NotFound,
            MomentsError::NoReader | MomentsError::NotReady => Self::Invalid(error.to_string()),
            MomentsError::AlreadyWorking => {
                Self::Conflict("The footage is being gone through already.")
            }
            MomentsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<FilmsError> for AppError {
    fn from(error: FilmsError) -> Self {
        match error {
            FilmsError::NotFound => Self::NotFound,
            FilmsError::InvalidLength | FilmsError::NoWorker | FilmsError::NoVideos => {
                Self::Invalid(error.to_string())
            }
            FilmsError::Render(ShortsError::AlreadyWorking) => {
                Self::Conflict("The story is being rendered already.")
            }
            FilmsError::Render(ShortsError::Accepted) => {
                Self::Conflict("The film was accepted; take that back to render another.")
            }
            FilmsError::Render(error) => error.into(),
            FilmsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<PlansError> for AppError {
    fn from(error: PlansError) -> Self {
        match error {
            PlansError::NotFound => Self::NotFound,
            PlansError::NoEditor
            | PlansError::NoMoments
            | PlansError::InvalidFootage
            | PlansError::InvalidGraphic
            | PlansError::UnknownLetter(_)
            | PlansError::InvalidLine
            | PlansError::TooManyParts => Self::Invalid(error.to_string()),
            PlansError::AlreadyWorking => Self::Conflict("A plan is being made already."),
            PlansError::OtherParts => {
                Self::Conflict("The parts changed meanwhile. Look at them again.")
            }
            PlansError::Database(error) => Self::Database(error),
        }
    }
}

impl From<StoriesError> for AppError {
    fn from(error: StoriesError) -> Self {
        match error {
            StoriesError::NotFound => Self::NotFound,
            StoriesError::InvalidLength | StoriesError::InvalidVideos => {
                Self::Invalid(error.to_string())
            }
            StoriesError::Database(error) => Self::Database(error),
        }
    }
}

impl From<NarrationsError> for AppError {
    fn from(error: NarrationsError) -> Self {
        match error {
            NarrationsError::NotFound => Self::NotFound,
            NarrationsError::InvalidPart => Self::Invalid(error.to_string()),
            NarrationsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<ReadingsError> for AppError {
    fn from(error: ReadingsError) -> Self {
        match error {
            ReadingsError::NotFound => Self::NotFound,
            ReadingsError::NoWorker => Self::Invalid(error.to_string()),
            ReadingsError::AlreadyWorking => Self::Conflict("The clip is being checked already."),
            ReadingsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<ChecksError> for AppError {
    fn from(error: ChecksError) -> Self {
        match error {
            ChecksError::NotFound => Self::NotFound,
            ChecksError::NoReviewer | ChecksError::EvidenceFull => Self::Invalid(error.to_string()),
            ChecksError::Confirmed => {
                Self::Conflict("It is in the deliverable's evidence already; edit it there.")
            }
            ChecksError::Reading(error) => error.into(),
            ChecksError::Database(error) => Self::Database(error),
        }
    }
}

impl From<FetchError> for AppError {
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::Claim(error) => error.into(),
            FetchError::Store(error) => Self::Store(error),
            FetchError::Database(error) => Self::Database(error),
        }
    }
}

impl From<CorrectionsError> for AppError {
    fn from(error: CorrectionsError) -> Self {
        match error {
            CorrectionsError::NotFound => Self::NotFound,
            CorrectionsError::Changed => Self::Conflict(
                "A line changed meanwhile. Close this and open it again to see how it reads now.",
            ),
            CorrectionsError::TooLong => Self::Invalid(error.to_string()),
            CorrectionsError::Database(error) => Self::Database(error),
        }
    }
}

impl From<ReportError> for AppError {
    fn from(error: ReportError) -> Self {
        match error {
            ReportError::ClaimLost => Self::Conflict("The worker does not hold this claim."),
            ReportError::NotThisJob | ReportError::InvalidPart => Self::Invalid(error.to_string()),
            ReportError::Database(error) => Self::Database(error),
        }
    }
}

impl From<OpenClipError> for AppError {
    fn from(error: OpenClipError) -> Self {
        match error {
            OpenClipError::NotFound => Self::NotFound,
            OpenClipError::Store(error) => Self::Store(error),
            OpenClipError::Database(error) => Self::Database(error),
        }
    }
}

impl From<ContractsError> for AppError {
    fn from(error: ContractsError) -> Self {
        match error {
            ContractsError::NotFound => Self::NotFound,
            ContractsError::InvalidFee => Self::Invalid(error.to_string()),
            ContractsError::Database(error) => Self::Database(error),
        }
    }
}
