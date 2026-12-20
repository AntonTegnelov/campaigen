//! Gmail: the [`Mailbox`] trait on the Gmail REST API.
//!
//! The first fetch imports the last year of mail, page by page, and then
//! follows the account's history from the point the import started, so no
//! mail that arrives during the import is missed. Mail is fetched raw and
//! parsed here, so headers and bodies are read the same way whatever client
//! wrote them.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use base64::Engine;
use base64::alphabet::URL_SAFE;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD};
use mailparse::{DispositionType, MailAddr, MailHeaderMap, ParsedMail};
use reqwest::{Method, RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use url::Url;

use super::mail::{
    FetchedMail, MailPage, Mailbox, MailboxError, MailboxFuture, OutgoingMail, SendFuture,
};

/// Resolves to an access token for the Gmail API.
pub type TokenFuture<'a> = Pin<Box<dyn Future<Output = Result<String, MailboxError>> + Send + 'a>>;

/// Hands out access tokens for one Google account.
pub trait AccessTokens: Send + Sync {
    fn access_token(&self) -> TokenFuture<'_>;
}

/// The mail the first fetch of a mailbox imports, in Gmail's search
/// syntax: the last year, without drafts. Older mail stays in Gmail.
const IMPORT_QUERY: &str = "newer_than:365d -in:drafts";

/// Gmail's base64url, which may or may not be padded.
const BASE64URL: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new()
        .with_encode_padding(false)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub struct GmailMailbox {
    http: reqwest::Client,
    /// The Gmail API's root, `https://gmail.googleapis.com/` outside tests.
    api: Url,
    /// The mailbox's own address.
    address: String,
    tokens: Arc<dyn AccessTokens>,
}

/// Where the next fetch continues, kept as the mailbox's cursor.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
enum Cursor {
    /// Importing past mail. `history_id` is where the history continues
    /// once the import is done.
    Import {
        history_id: String,
        page: Option<String>,
    },
    /// Following the history after `history_id`.
    History {
        history_id: String,
        page: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    history_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageList {
    #[serde(default)]
    messages: Vec<MessageRef>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageRef {
    id: String,
    #[serde(default)]
    label_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryList {
    #[serde(default)]
    history: Vec<HistoryRecord>,
    next_page_token: Option<String>,
    history_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryRecord {
    #[serde(default)]
    messages_added: Vec<MessageAdded>,
}

#[derive(Deserialize)]
struct MessageAdded {
    message: MessageRef,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMessage {
    id: String,
    /// Milliseconds since the epoch, when Gmail received the mail.
    internal_date: String,
    raw: String,
}

#[derive(Serialize)]
struct SendRequest {
    raw: String,
}

#[derive(Deserialize)]
struct SendResponse {
    id: String,
}

/// Labels of mail that is not part of a conversation with anyone.
const SKIPPED_LABELS: [&str; 3] = ["DRAFT", "SPAM", "TRASH"];

impl GmailMailbox {
    /// A mailbox at `address`, reached through the API at `api` with
    /// `http`, which should carry a request timeout.
    #[must_use]
    pub fn new(
        http: reqwest::Client,
        api: Url,
        address: String,
        tokens: Arc<dyn AccessTokens>,
    ) -> Self {
        Self {
            http,
            api,
            address,
            tokens,
        }
    }

    async fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, MailboxError> {
        let url = self
            .api
            .join(&format!("gmail/v1/users/me/{path}"))
            .expect("the API paths are valid URL paths");
        let token = self.tokens.access_token().await?;
        Ok(self.http.request(method, url).bearer_auth(token))
    }

    /// Sends a read request and parses its answer; `Ok(None)` when Gmail
    /// answers 404.
    async fn read<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<T>, MailboxError> {
        let response = self
            .request(Method::GET, path)
            .await?
            .query(query)
            .send()
            .await
            .map_err(|error| MailboxError::Provider(error.to_string()))?;
        match response.status() {
            StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => response
                .json()
                .await
                .map(Some)
                .map_err(|error| MailboxError::Provider(format!("unreadable answer: {error}"))),
            status => Err(refusal(status, response).await),
        }
    }

    async fn start_import(&self) -> Result<Cursor, MailboxError> {
        let profile: Profile = self
            .read("profile", &[])
            .await?
            .ok_or_else(|| MailboxError::Provider("the account has no profile".to_owned()))?;
        Ok(Cursor::Import {
            history_id: profile.history_id,
            page: None,
        })
    }

    async fn fetch_page(&self, cursor: Option<String>) -> Result<MailPage, MailboxError> {
        let cursor = match cursor {
            Some(raw) => serde_json::from_str(&raw).map_err(|error| {
                MailboxError::Provider(format!("the stored cursor {raw:?} is unreadable: {error}"))
            })?,
            None => self.start_import().await?,
        };
        let (ids, next, more) = match cursor {
            Cursor::Import { history_id, page } => {
                let mut query = vec![("q", IMPORT_QUERY), ("maxResults", "100")];
                if let Some(page) = &page {
                    query.push(("pageToken", page));
                }
                let list: MessageList = self
                    .read("messages", &query)
                    .await?
                    .ok_or_else(|| MailboxError::Provider("the mail list is gone".to_owned()))?;
                let ids = list
                    .messages
                    .into_iter()
                    .map(|message| message.id)
                    .collect();
                let next = match list.next_page_token {
                    Some(page) => Cursor::Import {
                        history_id,
                        page: Some(page),
                    },
                    None => Cursor::History {
                        history_id,
                        page: None,
                    },
                };
                (ids, next, true)
            }
            Cursor::History { history_id, page } => {
                let mut query = vec![
                    ("startHistoryId", history_id.as_str()),
                    ("historyTypes", "messageAdded"),
                ];
                if let Some(page) = &page {
                    query.push(("pageToken", page));
                }
                let Some(list) = self.read::<HistoryList>("history", &query).await? else {
                    // Gmail keeps history for about a week; past that, the
                    // import starts again, and mail already kept stays once.
                    let restart = self.start_import().await?;
                    return Ok(MailPage {
                        mail: Vec::new(),
                        next_cursor: serde_json::to_string(&restart).expect("a cursor serializes"),
                        more: true,
                    });
                };
                let mut ids: Vec<String> = list
                    .history
                    .into_iter()
                    .flat_map(|record| record.messages_added)
                    .map(|added| added.message)
                    .filter(|message| {
                        !message
                            .label_ids
                            .iter()
                            .any(|label| SKIPPED_LABELS.contains(&label.as_str()))
                    })
                    .map(|message| message.id)
                    .collect();
                ids.sort_unstable();
                ids.dedup();
                match list.next_page_token {
                    Some(page) => (
                        ids,
                        Cursor::History {
                            history_id,
                            page: Some(page),
                        },
                        true,
                    ),
                    None => (
                        ids,
                        Cursor::History {
                            history_id: list.history_id,
                            page: None,
                        },
                        false,
                    ),
                }
            }
        };

        let mail = self.fetch_messages(ids).await?;
        Ok(MailPage {
            mail,
            next_cursor: serde_json::to_string(&next).expect("a cursor serializes"),
            more,
        })
    }

    /// The readable mail among the messages `ids`.
    async fn fetch_messages(&self, ids: Vec<String>) -> Result<Vec<FetchedMail>, MailboxError> {
        let mut mail = Vec::with_capacity(ids.len());
        for id in ids {
            // Mail deleted since it was listed is gone; there is nothing to keep.
            if let Some(message) = self
                .read::<RawMessage>(&format!("messages/{id}"), &[("format", "raw")])
                .await?
            {
                // One unreadable message must not stop the mailbox from
                // syncing: the cursor moves past it, and the log says which.
                match parse_message(&message) {
                    Ok(parsed) => mail.push(parsed),
                    Err(reason) => tracing::warn!(
                        mailbox = %self.address,
                        message = %message.id,
                        %reason,
                        "skipped a Gmail message that could not be read"
                    ),
                }
            }
        }
        Ok(mail)
    }

    async fn send_mail(&self, outgoing: OutgoingMail) -> Result<String, MailboxError> {
        // Mail goes only to the one approved address: anything that would
        // add recipients or headers is refused before it reaches Gmail.
        let has_separator = outgoing
            .to
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || ",;<>\"".contains(c));
        let single_address = !has_separator
            && mailparse::addrparse(&outgoing.to).is_ok_and(|list| {
                matches!(list.as_slice(), [MailAddr::Single(single)] if single.addr == outgoing.to)
            });
        if !single_address {
            return Err(MailboxError::Provider(format!(
                "{:?} is not a single address",
                outgoing.to
            )));
        }
        let raw = BASE64URL.encode(compose(&self.address, &outgoing));
        let response = self
            .request(Method::POST, "messages/send")
            .await?
            .json(&SendRequest { raw })
            .send()
            .await
            .map_err(|error| {
                if error.is_connect() || error.is_builder() {
                    MailboxError::Provider(error.to_string())
                } else {
                    MailboxError::Unconfirmed(error.to_string())
                }
            })?;
        let status = response.status();
        if status.is_success() {
            let sent: SendResponse = response.json().await.map_err(|error| {
                MailboxError::Unconfirmed(format!("unreadable answer: {error}"))
            })?;
            Ok(sent.id)
        } else if status.is_server_error() {
            Err(MailboxError::Unconfirmed(format!(
                "Gmail answered {status}"
            )))
        } else {
            Err(refusal(status, response).await)
        }
    }
}

impl Mailbox for GmailMailbox {
    fn fetch(&self, cursor: Option<String>) -> MailboxFuture<'_> {
        Box::pin(self.fetch_page(cursor))
    }

    fn send(&self, mail: OutgoingMail) -> SendFuture<'_> {
        Box::pin(self.send_mail(mail))
    }
}

/// The error for a request Gmail refused.
///
/// A 401 is not taken as a revoked connection: Gmail answers it for an
/// access token that has just expired too. A revoked grant shows when the
/// token source can no longer get a token.
async fn refusal(status: StatusCode, response: reqwest::Response) -> MailboxError {
    let detail = response.text().await.unwrap_or_default();
    MailboxError::Provider(format!("Gmail answered {status}: {detail}"))
}

/// Reads a raw Gmail message into a fetched mail.
fn parse_message(message: &RawMessage) -> Result<FetchedMail, MailboxError> {
    let unreadable =
        |what: &str| MailboxError::Provider(format!("message {} has {what}", message.id));
    let bytes = BASE64URL
        .decode(&message.raw)
        .map_err(|_| unreadable("raw content that is not base64url"))?;
    let parsed =
        mailparse::parse_mail(&bytes).map_err(|_| unreadable("an unreadable MIME structure"))?;
    let millis: i128 = message
        .internal_date
        .parse()
        .map_err(|_| unreadable("an unreadable date"))?;
    let sent_at = OffsetDateTime::from_unix_timestamp_nanos(millis * 1_000_000)
        .map_err(|_| unreadable("a date out of range"))?;

    let from = addresses(&parsed, "From")
        .into_iter()
        .next()
        .unwrap_or_default();
    let to = ["To", "Cc", "Bcc"]
        .into_iter()
        .flat_map(|header| addresses(&parsed, header))
        .collect();
    Ok(FetchedMail {
        provider_id: message.id.clone(),
        from,
        to,
        subject: parsed
            .headers
            .get_first_value("Subject")
            .unwrap_or_default(),
        body: text_of(&parsed).unwrap_or_default(),
        sent_at,
    })
}

/// The addresses in every header named `name`. A header that does not parse
/// as addresses contributes none.
fn addresses(mail: &ParsedMail<'_>, name: &str) -> Vec<String> {
    // Each header is parsed before its encoded words are decoded, so a
    // decoded name holding a comma or an `@` is not read as addresses.
    mail.headers
        .get_all_headers(name)
        .into_iter()
        .filter_map(|header| mailparse::addrparse_header(header).ok())
        .flat_map(|list| list.iter().cloned().collect::<Vec<_>>())
        .flat_map(|address| match address {
            MailAddr::Single(single) => vec![single.addr],
            MailAddr::Group(group) => group.addrs.into_iter().map(|single| single.addr).collect(),
        })
        .collect()
}

/// The mail's text, with Unix line ends: its first plain-text part that is
/// not an attachment, or else its first HTML part with the markup taken out.
fn text_of(mail: &ParsedMail<'_>) -> Option<String> {
    let mut parts = Vec::new();
    collect_parts(mail, &mut parts);
    let readable = |mimetype: &str| {
        parts
            .iter()
            .find(|part| {
                part.ctype.mimetype.eq_ignore_ascii_case(mimetype)
                    && part.get_content_disposition().disposition != DispositionType::Attachment
            })
            .and_then(|part| part.get_body().ok())
    };
    readable("text/plain")
        .or_else(|| readable("text/html").map(|html| strip_html(&html)))
        .map(|text| text.replace("\r\n", "\n").trim().to_owned())
}

fn collect_parts<'m, 'a>(mail: &'m ParsedMail<'a>, parts: &mut Vec<&'m ParsedMail<'a>>) {
    if mail.subparts.is_empty() {
        parts.push(mail);
    }
    for part in &mail.subparts {
        collect_parts(part, parts);
    }
}

/// HTML as readable text: scripts and styles dropped, block ends as line
/// breaks, other tags removed and the common entities decoded.
fn strip_html(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let after = &rest[start..];
        let lower = after.get(..8).unwrap_or(after).to_ascii_lowercase();
        let skipped_block = ["<script", "<style"]
            .into_iter()
            .find(|open| lower.starts_with(open));
        if let Some(open) = skipped_block {
            let close = format!("</{}", &open[1..]);
            let end = after
                .to_ascii_lowercase()
                .find(&close)
                .map_or(after.len(), |at| {
                    after[at..].find('>').map_or(after.len(), |gt| at + gt + 1)
                });
            rest = &after[end..];
            continue;
        }
        let Some(end) = after.find('>') else {
            rest = "";
            break;
        };
        let tag = after[1..end].trim_start_matches('/').to_ascii_lowercase();
        if ["br", "p", "div", "li", "tr", "h1", "h2", "h3"]
            .iter()
            .any(|name| {
                tag == *name || tag.starts_with(&format!("{name} ")) || tag == format!("{name}/")
            })
        {
            text.push('\n');
        }
        rest = &after[end + 1..];
    }
    text.push_str(rest);
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The outgoing mail as an RFC 5322 message in UTF-8 plain text.
fn compose(from: &str, mail: &OutgoingMail) -> String {
    let subject = format!("=?UTF-8?B?{}?=", STANDARD.encode(&mail.subject));
    let body = STANDARD.encode(&mail.body);
    let mut lines: Vec<&str> = Vec::new();
    let mut rest = body.as_str();
    while rest.len() > 76 {
        let (line, tail) = rest.split_at(76);
        lines.push(line);
        rest = tail;
    }
    lines.push(rest);
    format!(
        "From: {from}\r\nTo: {}\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        mail.to,
        lines.join("\r\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_becomes_text_without_markup_scripts_or_styles() {
        let html = "<html><head><style>p { color: red }</style></head><body>\
                    <p>Hi&nbsp;there,</p><script>alert(1)</script><div>A &amp; B</div></body></html>";

        assert_eq!(strip_html(html).trim(), "Hi there,\n\nA & B");
    }

    #[test]
    fn a_composed_mail_parses_back_to_what_was_sent() {
        let outgoing = OutgoingMail {
            to: "yara@example.com".to_owned(),
            subject: "Nyckel till demot: räksmörgås".to_owned(),
            body: "Hej Yara,\nhär är din nyckel.\n".repeat(20),
        };

        let raw = compose("studio@parabel.test", &outgoing);
        let parsed = mailparse::parse_mail(raw.as_bytes()).unwrap();

        assert_eq!(
            parsed.headers.get_first_value("Subject").unwrap(),
            outgoing.subject
        );
        assert_eq!(parsed.headers.get_first_value("To").unwrap(), outgoing.to);
        assert_eq!(parsed.get_body().unwrap(), outgoing.body);
    }
}
