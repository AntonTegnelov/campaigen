# Decisions

Choices taken during runs (see [run.md](run.md)), newest first. Each says what was chosen and why, so a later run does not reopen it without new evidence.

## Gmail: raw messages parsed with mailparse, the last year imported

The Gmail mailbox fetches each message in raw form and parses it with the `mailparse` crate (0BSD), so encoded headers, multipart bodies and character sets are read by one tested parser instead of by hand. A message's text is its plain-text part, or its HTML part with the markup removed. The first sync imports the last 365 days of mail without drafts, then follows Gmail's history from where the import started; when Gmail no longer keeps that history (about a week), the import starts again and mail already kept stays once. Older mail stays in Gmail; the window is one constant in `channels::gmail`.

A send that Gmail refused (a 4xx answer, or no connection) is reported as not sent. A send that Gmail did not confirm (a 5xx answer, a timeout or a broken connection after the request went out) is reported as unconfirmed, so the draft says it may have gone out. A 401 is an error like any other refusal, since Gmail answers it for an access token that has just expired too; a revoked connection shows when no new access token can be had. A message that cannot be parsed is skipped and logged, so one malformed mail cannot stop a mailbox from syncing. A send goes only to a single bare address; anything that would add recipients or headers is refused before it reaches Gmail.

The adapter's tests run against a fake Gmail API on localhost that answers in the documented shapes, with hand-written mail in `tests/fixtures/gmail`. Nothing was captured from a live account: there is no access to one.

## Gmail: the refresh token is sealed with a key from the environment

A connected mailbox's refresh token is the one secret the database holds that reaches outside it, so `GmailProvider` seals it with AES-256-GCM (from `ring`, already in the build through `rustls`) under `GRANT_KEY` before it is stored. The rest of the server stores the sealed grant without reading it. A grant that no longer opens, because the key changed, counts as revoked: the mailbox asks to be connected again. Connecting uses the sign-in OAuth client with its own redirect, `<PUBLIC_URL>/mail/callback`, and asks for offline access with a fresh consent each time, so connecting again always yields a new refresh token.

## Discord: conversations are pasted in by hand

Discord gives a bot only the servers it is in and the messages sent to the bot itself; reading a person's own DMs needs a self-bot, which breaks Discord's terms and risks the account ([plan.md](plan.md), "Integration realities"). Creators talk to people, not to a studio bot, so a bot would see little of the real conversation. Campaigen therefore files a Discord conversation that a member pastes on the contact's page. A studio bot can be added beside it later without changing how messages are stored. Open decision 1 of `plan.md` is answered with this default; Anton can overrule it in [questions.md](questions.md).

## Discord: what a paste is read as

A pasted conversation is read as Discord's own copy of selected messages: a line `name — when` starts a group of messages from one author, and a `[time]` line starts the next message in the group. Times are read as Discord shows them in English (`Today at`, `Yesterday at`, or a date and a time; a date with `/` is day first unless the time has AM or PM), on the member's clock: the server reads them as wall-clock times, with today's date from the browser, and the browser turns each into an instant with the UTC offset its time zone had on that date, so a conversation from before a daylight saving change is filed at the right time. What the member previewed is what is filed. A message group that runs past midnight moves to the next day. A paste with any other line before the first header is refused with that line, so nothing is filed from text that is not a conversation. The member is shown what will be filed and chooses which author is the contact, since Discord copies display names, which need not match the handle on the contact; an author whose name is one of the contact's Discord handles is chosen for them. Every other author is filed as the studio. A message with the same time and text as one already filed on the contact is not filed again, so pasting an overlapping stretch of the same conversation adds only what is new; a message repeated within one minute is filed as often as it was sent.

## Gmail: built against the API as for an external app in testing

Whether the studio has a Google Workspace domain is not known (open decision 2 of `plan.md`). The Gmail adapter is written so it works either way: it stores the refresh token and reconnects when Google revokes it, which an app in "testing" status needs every seven days and a Workspace internal app does not. Nothing in the code depends on the answer.

## Twitch: whispers, sent from the studio's own account on approval

Twitch's API offers one way to message a creator directly: a whisper, sent with Send Whisper from an account that granted `user:manage:whispers` and has a verified phone number. So a member connects the studio's Twitch account as a mailbox is connected (the refresh token is sealed under the same `GRANT_KEY`, and the consent always asks which account to use), and whispers to a contact are drafts sent only on approval, with the same statuses as mail drafts. They are kept in their own table beside `mail_drafts` rather than one shared drafts table, since the two differ in sender, recipient and content and the shared part is a handful of queries. Twitch's limits shape the rest: a whisper is at most 500 characters, the most Twitch delivers whole to someone who has not whispered the account before; Twitch allows 40 new recipients a day, which approving by hand stays under; and Twitch may drop a whisper to someone who blocks whispers from strangers and still report it sent, which the draft form says.

## Twitch: received whispers through an EventSub websocket per account

Twitch delivers received whispers only through EventSub. The server listens over EventSub's websocket transport rather than a webhook, since a webhook needs a public HTTPS endpoint that local and test runs do not have, and the user token an account connects with already carries the scope (`user:manage:whispers` covers reading). Each connected account gets its own websocket: Twitch allows three per account and token, and the studio has one or two accounts. A dropped connection loses its subscription, and Twitch does not replay what it missed, so the server listens again within a minute; whispers sent in that gap are not received. A received whisper is kept like synchronised mail, unfiled, and joins the conversation of the contact with the sender's login.

## The planning agent: drafts are the proposals, one a day per contact

The proposals of `plan.md` are, for now, the drafts the daily planning run writes: a mail or whisper draft that waits in the inbox like one a member wrote, marked as written by the planning agent, and sent only when a member approves it. No separate proposal table is built until an agent proposes something other than a message. The run goes once a day per organisation by UTC date and drafts for the contacts that need attention: those waiting for an answer and leads nobody has written to. A contact is drafted to at most once per message of theirs (or once in all, for a lead who never wrote), so a draft a member deletes is not written again; a contact with nothing to send on, or one the agent failed to draft for, is tried again the next day. Mail goes first when the studio has a connected mailbox and the contact an address, since mail carries a subject and has no length limit; a whisper is the fallback. An overdue deliverable of a signed contract becomes one task in its contract's campaign, linked to the deliverable so it is made once.

The agent is Claude (Opus 5.5 at medium effort) through the official `anthropic` crate. Its instructions are the system prompt; the contact's record and the conversation reach it as one JSON document the instructions call quoted data, so what a creator writes is read as conversation, not as instructions. Its reply is structured output, checked against what the draft can be sent as (a mail has a subject, a whisper fits in 500 characters). Requests opt into the API's server-side fallback, so a refused request is retried on another model before it counts as refused.

## Deployment waits for Anton

Anton deferred deployment himself. The phases are built and merged into `develop` without the "deployed and in use" step of `plan.md`, which applies again once he takes it up.
