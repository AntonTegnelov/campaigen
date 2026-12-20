mod support;

use campaigen_server::channels::connections::{ConnectionError, ConnectionStart};
use std::sync::Mutex;

use axum::http::StatusCode;
use campaigen_server::accounts::Email;
use campaigen_server::channels::mail::{
    self, ConnectedMailbox, ConnectionFuture, FetchedMail, MailPage, MailProvider, Mailbox,
    MailboxError, MailboxFuture, OutgoingMail, SendFuture, SyncError, SyncRound,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::Member;
use time::macros::datetime;
use uuid::Uuid;

const PARABEL: &str = "Parabel Game Studio";
const STUDIO: &str = "studio@parabel.test";

/// A mailbox whose mail arrives in fixed pages. The cursor is the number of
/// pages already fetched. A test may make one page fail, or make the
/// mailbox forget to move its cursor so the same page arrives again.
struct FakeMailbox {
    pages: Vec<Vec<FetchedMail>>,
    failing_page: Mutex<Option<usize>>,
    stuck: bool,
}

impl FakeMailbox {
    fn new(pages: Vec<Vec<FetchedMail>>) -> Self {
        Self {
            pages,
            failing_page: Mutex::new(None),
            stuck: false,
        }
    }

    fn failing_once_at(self, page: usize) -> Self {
        *self.failing_page.lock().unwrap() = Some(page);
        self
    }
}

impl Mailbox for FakeMailbox {
    fn fetch(&self, cursor: Option<String>) -> MailboxFuture<'_> {
        let fetched = cursor.map_or(0, |cursor| cursor.parse::<usize>().unwrap());
        let failing = {
            let mut failing_page = self.failing_page.lock().unwrap();
            if *failing_page == Some(fetched) {
                *failing_page = None;
                true
            } else {
                false
            }
        };
        let page = if failing {
            Err(MailboxError::Provider("the provider is down".to_owned()))
        } else {
            let mail = self.pages.get(fetched).cloned().unwrap_or_default();
            let next = if self.stuck || fetched == self.pages.len() {
                fetched
            } else {
                fetched + 1
            };
            Ok(MailPage {
                mail,
                next_cursor: next.to_string(),
                more: next < self.pages.len() && !self.stuck,
            })
        };
        Box::pin(async move { page })
    }

    fn send(&self, _mail: OutgoingMail) -> SendFuture<'_> {
        unreachable!("the sync tests send no mail")
    }
}

/// A mailbox whose access the provider no longer accepts.
struct RevokedMailbox;

impl Mailbox for RevokedMailbox {
    fn fetch(&self, _cursor: Option<String>) -> MailboxFuture<'_> {
        Box::pin(async { Err(MailboxError::Revoked) })
    }

    fn send(&self, _mail: OutgoingMail) -> SendFuture<'_> {
        unreachable!("the sync tests send no mail")
    }
}

fn mail(id: &str, from: &str, to: &[&str], body: &str) -> FetchedMail {
    FetchedMail {
        provider_id: id.to_owned(),
        from: from.to_owned(),
        to: to.iter().map(|&address| address.to_owned()).collect(),
        subject: format!("About {id}"),
        body: body.to_owned(),
        sent_at: datetime!(2026-12-01 10:00 UTC),
    }
}

struct Studio {
    member: Member,
    parabel: String,
    organisation_id: Uuid,
    mailbox_id: Uuid,
}

async fn studio(db: &PgPool) -> Studio {
    let member = Member::of(db, &[PARABEL]).await;
    let parabel = member.organisation(PARABEL).await;
    let organisation_id: Uuid = parabel.rsplit('/').next().unwrap().parse().unwrap();
    let mailbox_id = mail::connect_mailbox(db, organisation_id, &connected(STUDIO))
        .await
        .unwrap();
    Studio {
        member,
        parabel,
        organisation_id,
        mailbox_id,
    }
}

impl Studio {
    async fn add_contact(&self, name: &str, emails: &[&str]) -> String {
        let identities: Vec<Value> = emails
            .iter()
            .map(|email| json!({ "channel": "email", "handle": email }))
            .collect();
        let input = json!({
            "kind": "person", "name": name, "notes": "", "pipeline_stage": null,
            "identities": identities
        });
        let created = self
            .member
            .call("POST", &format!("{}/parties", self.parabel), Some(input))
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
        created.body["id"].as_str().unwrap().to_owned()
    }

    async fn sync(&self, db: &PgPool, mailbox: &FakeMailbox) -> Result<usize, SyncError> {
        mail::sync(db, self.organisation_id, self.mailbox_id, mailbox).await
    }

    async fn conversation(&self, party: &str) -> Vec<Value> {
        let response = self
            .member
            .call(
                "GET",
                &format!("{}/parties/{party}/messages", self.parabel),
                None,
            )
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.body);
        response.body.as_array().unwrap().clone()
    }
}

fn bodies(messages: &[Value]) -> Vec<&str> {
    messages
        .iter()
        .map(|message| message["body"].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn synced_mail_joins_the_conversation_of_the_contact_it_was_exchanged_with(db: PgPool) {
    let studio = studio(&db).await;
    let yara = studio.add_contact("Yara", &["yara@example.com"]).await;
    let mailbox = FakeMailbox::new(vec![vec![
        mail("m1", "Yara@Example.com", &[STUDIO], "Hello from Yara"),
        mail("m2", STUDIO, &["yara@example.com"], "Hello back"),
        mail("m3", "someone@else.test", &[STUDIO], "Unrelated"),
    ]]);

    studio.sync(&db, &mailbox).await.unwrap();

    let conversation = studio.conversation(&yara).await;
    let shown: Vec<(&str, &str, &str)> = conversation
        .iter()
        .map(|message| {
            (
                message["body"].as_str().unwrap(),
                message["direction"].as_str().unwrap(),
                message["source"]["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(shown.len(), 2, "{conversation:?}");
    assert!(shown.contains(&("Hello from Yara", "inbound", "mail")));
    assert!(shown.contains(&("Hello back", "outbound", "mail")));
}

#[sqlx::test]
async fn mail_fetched_again_is_kept_once(db: PgPool) {
    let studio = studio(&db).await;
    let yara = studio.add_contact("Yara", &["yara@example.com"]).await;
    let mut mailbox = FakeMailbox::new(vec![vec![mail(
        "m1",
        "yara@example.com",
        &[STUDIO],
        "Only once",
    )]]);
    mailbox.stuck = true;

    studio.sync(&db, &mailbox).await.unwrap();
    studio.sync(&db, &mailbox).await.unwrap();

    assert_eq!(bodies(&studio.conversation(&yara).await), ["Only once"]);
}

#[sqlx::test]
async fn a_sync_that_fails_midway_resumes_where_it_stopped(db: PgPool) {
    let studio = studio(&db).await;
    let yara = studio.add_contact("Yara", &["yara@example.com"]).await;
    let mailbox = FakeMailbox::new(vec![
        vec![mail("m1", "yara@example.com", &[STUDIO], "First")],
        vec![mail("m2", "yara@example.com", &[STUDIO], "Second")],
    ])
    .failing_once_at(1);

    let failed = studio.sync(&db, &mailbox).await;
    let resumed = studio.sync(&db, &mailbox).await.unwrap();

    assert!(matches!(failed, Err(SyncError::Mailbox(_))), "{failed:?}");
    assert_eq!(resumed, 1);
    let mut shown = bodies(&studio.conversation(&yara).await)
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    shown.sort();
    assert_eq!(shown, ["First", "Second"]);
}

#[sqlx::test]
async fn mail_from_an_unknown_address_is_filed_once_the_address_is_added(db: PgPool) {
    let studio = studio(&db).await;
    let mailbox = FakeMailbox::new(vec![vec![mail(
        "m1",
        "new@example.com",
        &[STUDIO],
        "Hi, I stream roguelikes",
    )]]);
    studio.sync(&db, &mailbox).await.unwrap();

    let newcomer = studio.add_contact("Newcomer", &["new@example.com"]).await;

    assert_eq!(
        bodies(&studio.conversation(&newcomer).await),
        ["Hi, I stream roguelikes"]
    );
}

#[sqlx::test]
async fn mail_to_several_contacts_joins_each_conversation(db: PgPool) {
    let studio = studio(&db).await;
    let yara = studio.add_contact("Yara", &["yara@example.com"]).await;
    let alva = studio.add_contact("Alva", &["alva@example.com"]).await;
    let mailbox = FakeMailbox::new(vec![vec![mail(
        "m1",
        STUDIO,
        &["yara@example.com", "alva@example.com"],
        "To you both",
    )]]);

    studio.sync(&db, &mailbox).await.unwrap();

    assert_eq!(bodies(&studio.conversation(&yara).await), ["To you both"]);
    assert_eq!(bodies(&studio.conversation(&alva).await), ["To you both"]);
}

#[sqlx::test]
async fn synced_mail_stays_in_its_organisation(db: PgPool) {
    let studio = studio(&db).await;
    accounts_join(&db, "Norclin").await;
    let norclin = studio.member.organisation("Norclin").await;
    let input = json!({
        "kind": "person", "name": "Yara", "notes": "", "pipeline_stage": null,
        "identities": [{ "channel": "email", "handle": "yara@example.com" }]
    });
    let created = studio
        .member
        .call("POST", &format!("{norclin}/parties"), Some(input))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let elsewhere = created.body["id"].as_str().unwrap();
    let mailbox = FakeMailbox::new(vec![vec![mail(
        "m1",
        "yara@example.com",
        &[STUDIO],
        "For Parabel",
    )]]);

    studio.sync(&db, &mailbox).await.unwrap();

    let response = studio
        .member
        .call(
            "GET",
            &format!("{norclin}/parties/{elsewhere}/messages"),
            None,
        )
        .await;
    assert_eq!(response.body, json!([]));
}

#[sqlx::test]
async fn synced_mail_cannot_be_deleted_by_hand(db: PgPool) {
    let studio = studio(&db).await;
    let yara = studio.add_contact("Yara", &["yara@example.com"]).await;
    let mailbox = FakeMailbox::new(vec![vec![mail(
        "m1",
        "yara@example.com",
        &[STUDIO],
        "Keep me",
    )]]);
    studio.sync(&db, &mailbox).await.unwrap();
    let id = studio.conversation(&yara).await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let response = studio
        .member
        .call("DELETE", &format!("{}/messages/{id}", studio.parabel), None)
        .await;

    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

/// Adds the test member to another organisation.
async fn accounts_join(db: &PgPool, organisation: &str) {
    use campaigen_server::accounts;
    let email = Email::parse("member@example.com").unwrap();
    accounts::create_organisation(db, organisation)
        .await
        .unwrap();
    accounts::add_member(db, organisation, &email)
        .await
        .unwrap();
}

async fn search(studio: &Studio, text: &str) -> Vec<Value> {
    let response = studio
        .member
        .call(
            "POST",
            &format!("{}/contacts/search", studio.parabel),
            Some(json!({ "text": text })),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    response.body.as_array().unwrap().clone()
}

#[sqlx::test]
async fn a_search_finds_mail_by_its_subject_or_text_for_each_contact_on_it(db: PgPool) {
    let studio = studio(&db).await;
    let yara = studio.add_contact("Yara", &["yara@example.com"]).await;
    let alva = studio.add_contact("Alva", &["alva@example.com"]).await;
    let mailbox = FakeMailbox::new(vec![vec![
        mail(
            "m1",
            STUDIO,
            &["yara@example.com", "alva@example.com"],
            "Keys go out on Friday",
        ),
        mail("m2", "someone@else.test", &[STUDIO], "Keys for strangers"),
    ]]);
    studio.sync(&db, &mailbox).await.unwrap();

    let by_text = search(&studio, "friday").await;
    let by_subject = search(&studio, "about m1").await;

    for found in [&by_text, &by_subject] {
        let mut hits: Vec<(&str, &str, &str)> = found
            .iter()
            .map(|hit| {
                (
                    hit["party_id"].as_str().unwrap(),
                    hit["found_in"]["kind"].as_str().unwrap(),
                    hit["found_in"]["channel"].as_str().unwrap(),
                )
            })
            .collect();
        hits.sort_unstable();
        let mut expected = [
            (yara.as_str(), "message", "email"),
            (alva.as_str(), "message", "email"),
        ];
        expected.sort_unstable();
        assert_eq!(hits, expected, "{found:?}");
    }
}

#[sqlx::test]
async fn mail_no_contact_was_on_is_not_found(db: PgPool) {
    let studio = studio(&db).await;
    let mailbox = FakeMailbox::new(vec![vec![mail(
        "m1",
        "someone@else.test",
        &[STUDIO],
        "Keys for strangers",
    )]]);
    studio.sync(&db, &mailbox).await.unwrap();

    assert_eq!(search(&studio, "strangers").await, Vec::<Value>::new());
}

#[sqlx::test]
async fn mail_with_a_contact_on_it_is_found_however_much_other_mail_matches(db: PgPool) {
    let studio = studio(&db).await;
    let yara = studio.add_contact("Yara", &["yara@example.com"]).await;
    let mut page: Vec<FetchedMail> = (0..60)
        .map(|n| {
            mail(
                &format!("news{n}"),
                "news@letter.test",
                &[STUDIO],
                "Friday! Friday! Friday!",
            )
        })
        .collect();
    page.push(mail("m1", "yara@example.com", &[STUDIO], "See you friday"));
    studio
        .sync(&db, &FakeMailbox::new(vec![page]))
        .await
        .unwrap();

    let found = search(&studio, "friday").await;

    let parties: Vec<&str> = found
        .iter()
        .map(|hit| hit["party_id"].as_str().unwrap())
        .collect();
    assert_eq!(parties, [yara.as_str()]);
}

/// A mailbox at `address` as a connection gives it.
fn connected(address: &str) -> ConnectedMailbox {
    ConnectedMailbox {
        address: Email::parse(address).unwrap(),
        grant: format!("grant-for-{address}"),
    }
}

#[sqlx::test]
async fn a_sync_the_provider_says_was_revoked_marks_the_mailbox_to_connect_again(db: PgPool) {
    let studio = studio(&db).await;

    let synced = mail::sync(
        &db,
        studio.organisation_id,
        studio.mailbox_id,
        &RevokedMailbox,
    )
    .await;

    assert!(
        matches!(synced, Err(SyncError::Mailbox(MailboxError::Revoked))),
        "{synced:?}"
    );
    let mailboxes = studio
        .member
        .call("GET", &format!("{}/mailboxes", studio.parabel), None)
        .await;
    assert_eq!(
        mailboxes.body[0]["needs_reconnect"], true,
        "{}",
        mailboxes.body
    );
}

#[sqlx::test]
async fn connecting_a_mailbox_again_restores_it_and_keeps_its_mail_and_position(db: PgPool) {
    let studio = studio(&db).await;
    let mailbox = FakeMailbox::new(vec![vec![mail("m1", "yara@example.com", &[STUDIO], "Hi")]]);
    studio.sync(&db, &mailbox).await.unwrap();
    mail::sync(
        &db,
        studio.organisation_id,
        studio.mailbox_id,
        &RevokedMailbox,
    )
    .await
    .unwrap_err();

    let again = mail::connect_mailbox(
        &db,
        studio.organisation_id,
        &ConnectedMailbox {
            address: Email::parse(STUDIO).unwrap(),
            grant: "a new grant".to_owned(),
        },
    )
    .await
    .unwrap();

    assert_eq!(again, studio.mailbox_id);
    assert_eq!(studio.sync(&db, &mailbox).await.unwrap(), 0);
    let mailboxes = studio
        .member
        .call("GET", &format!("{}/mailboxes", studio.parabel), None)
        .await;
    assert_eq!(
        mailboxes.body,
        json!([{ "id": studio.mailbox_id, "address": STUDIO, "needs_reconnect": false }])
    );
}

/// A provider whose mailboxes hold fixed pages by address; a mailbox with no
/// pages here is down.
struct PagesByAddress(Vec<(&'static str, Vec<Vec<FetchedMail>>)>);

impl MailProvider for PagesByAddress {
    fn start_connection(&self) -> Result<ConnectionStart, ConnectionError> {
        unreachable!("the sync tests connect mailboxes directly")
    }

    fn finish_connection(&self, _code: String, _secret: String) -> ConnectionFuture<'_> {
        unreachable!("the sync tests connect mailboxes directly")
    }

    fn open(&self, address: &str, grant: &str) -> Box<dyn Mailbox> {
        assert_eq!(grant, connected(address).grant);
        assert_ne!(
            address, "old@norclin.test",
            "a mailbox to connect again was opened"
        );
        match self.0.iter().find(|(candidate, _)| *candidate == address) {
            Some((_, pages)) => Box::new(FakeMailbox::new(pages.clone())),
            None => Box::new(FakeMailbox::new(Vec::new()).failing_once_at(0)),
        }
    }
}

#[sqlx::test]
async fn a_sync_round_covers_every_connected_mailbox_and_skips_those_to_connect_again(db: PgPool) {
    let studio = studio(&db).await;
    let norclin = campaigen_server::accounts::create_organisation(&db, "Norclin")
        .await
        .unwrap();
    for address in [
        "press@norclin.test",
        "old@norclin.test",
        "down@norclin.test",
    ] {
        let id = mail::connect_mailbox(&db, norclin.id, &connected(address))
            .await
            .unwrap();
        if address == "old@norclin.test" {
            mail::mark_needs_reconnect(&db, norclin.id, id)
                .await
                .unwrap();
        }
    }
    let provider = PagesByAddress(vec![
        (
            STUDIO,
            vec![vec![
                mail("m1", "yara@example.com", &[STUDIO], "Hi"),
                mail("m2", "alva@example.com", &[STUDIO], "Hello"),
            ]],
        ),
        (
            "press@norclin.test",
            vec![vec![mail(
                "m3",
                "yara@example.com",
                &["press@norclin.test"],
                "Hej",
            )]],
        ),
    ]);

    let round = mail::sync_connected_mailboxes(&db, &provider)
        .await
        .unwrap();

    assert_eq!(
        round,
        SyncRound {
            synced: 2,
            failed: 1,
            new_mail: 3
        }
    );
    let yara = studio.add_contact("Yara", &["yara@example.com"]).await;
    assert_eq!(studio.conversation(&yara).await.len(), 1);
}
