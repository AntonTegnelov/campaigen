# Decisions

Choices taken during runs (see [run.md](run.md)), newest first. Each says what was chosen and why, so a later run does not reopen it without new evidence.

## Stories: graphics are templates drawn as SVG by our own code

The graphics that explain a concept in a story are chosen from a few templates, which Claude only fills with words and numbers. They are drawn as SVG by a Rust crate the server and the worker share, which turns them into pictures with `resvg` (Apache-2.0 or MIT, a library, so nothing more is installed on an editor's computer) and a font of its own. The page shows a picture from the same crate, not the SVG, which a browser would draw with other fonts. So what a member approves is what is rendered.

Letting Claude write free graphics, as HTML or as code for an animation library, would allow more kinds, but every one would have to be looked at for text that runs over its edge, wrong proportions and invented numbers, it would run code a model wrote on a member's computer, and it needs a browser or Python there. Generated pictures and video were ruled out: they cost per second, look like what they are beside hand-drawn art, and cannot be trusted with a number. A story that needs a graphic no template has is a reason to add a template.

## Narration: the guide voice runs on the worker's computer, with sherpa-onnx and Supertonic

The guide voice only times the script and is never in a finished video, so it has to be clear, not beautiful, and a paid voice service would add an account and a cost for nothing a viewer hears. `sherpa-onnx` comes as a finished program for Windows and Linux and runs without a graphics card. Its voice is the Supertonic 3 model it offers (MIT, 139 MB in one folder), which speaks Swedish and English among 31 languages; both were tried, at about half the length of the speech on two busy cores. The voices made for Piper are no longer read by the program since its version 2, which leaves out the part that turned letters into their sounds, and Piper itself is installed as a Python package, which is more to set up on an editor's computer. When each word is said comes from `whisper.cpp`, which the worker has already, so the voice can be swapped for one that tells no times.

## YouTube discovery: recent videos found by search terms, scanned once a day

YouTube cannot be sampled the way Twitch is. Its Data API files no video under a game, so a group names search terms (usually the game's name) instead of categories, and search has its own quota of 100 calls a day, each page of results one call, so the live streams cannot be listed every quarter of an hour. Most creators who would cover a game on YouTube upload videos rather than stream, so a group's YouTube criteria judge channels by the average views of their recent videos instead of by live viewers. Once a day the server searches each term for the week's most viewed videos, within a budget of search pages that leaves room in the quota, and then refreshes the channels found in the last 28 days: their name, handle and subscribers, and the views of their latest uploads, which cost one unit per 50 channels or videos from the 10,000 a day the other calls share. The API key goes in the `x-goog-api-key` header, which keeps it out of URLs and logs. A separate `VideoDirectory` trait stands beside `StreamDirectory`, since the two platforms answer different questions. The adapter is tested against a fake YouTube on localhost answering in the documented shapes; nothing was captured from the live API, as there is no key yet (question 7 of [questions.md](questions.md)).

## Gmail: raw messages parsed with mailparse, the last year imported

The Gmail mailbox fetches each message in raw form and parses it with the `mailparse` crate (0BSD), so encoded headers, multipart bodies and character sets are read by one tested parser instead of by hand. A message's text is its plain-text part, or its HTML part with the markup removed. The first sync imports the last 365 days of mail without drafts, then follows Gmail's history from where the import started; when Gmail no longer keeps that history (about a week), the import starts again and mail already kept stays once. Older mail stays in Gmail; the window is one constant in `channels::gmail`.

A send that Gmail refused (a 4xx answer, or no connection) is reported as not sent. A send that Gmail did not confirm (a 5xx answer, a timeout or a broken connection after the request went out) is reported as unconfirmed, so the draft says it may have gone out. A 401 is an error like any other refusal, since Gmail answers it for an access token that has just expired too; a revoked connection shows when no new access token can be had. A message that cannot be parsed is skipped and logged, so one malformed mail cannot stop a mailbox from syncing. A send goes only to a single bare address; anything that would add recipients or headers is refused before it reaches Gmail.

The adapter's tests run against a fake Gmail API on localhost that answers in the documented shapes, with hand-written mail in `tests/fixtures/gmail`. Nothing was captured from a live account: there is no access to one.

## Gmail: the refresh token is sealed with a key from the environment

A connected mailbox's refresh token is the one secret the database holds that reaches outside it, so `GmailProvider` seals it with AES-256-GCM (from `ring`, already in the build through `rustls`) under `GRANT_KEY` before it is stored. The rest of the server stores the sealed grant without reading it. A grant that no longer opens, because the key changed, counts as revoked: the mailbox asks to be connected again. Connecting uses the sign-in OAuth client with its own redirect, `<PUBLIC_URL>/mail/callback`, and asks for offline access with a fresh consent each time, so connecting again always yields a new refresh token.

## Discord: a server per company, read by a bot, and direct messages pasted in

Anton chose both ways (27 December 2026): one Discord server per company as the main place to talk, and direct messages pasted in by hand. Checked first, in Discord's documentation in December 2026, was whether Discord offers anything better. It does not:

- An app can read a member's own direct messages only with `dm_channels.read`, which Discord gives to approved partners and has no public application for. The Social SDK reaches direct messages only between players of a game, back 72 hours.
- Discord's documentation lists no paid interface, business messaging or export of conversations.
- A program that signs in as a person (a self-bot) breaks Discord's Community Guidelines and risks the account.
- An app a member installs on their own account can add a "save this message" command that works in direct messages, one message at a time. Pasting takes a whole conversation at once, so it is not built. It would suit saving single messages from a phone.

A bot costs nothing. It may read what messages say (the Message Content intent) without applying to Discord as long as fewer than 10,000 people can see it.

**A server has one contact.** "Per company" is read as per company the studio talks with, so a member connects a server from the contact's page. The alternative is one server for the studio with a private channel per company, which saves making servers but shows every company the same server. Switching to it means linking channels to contacts instead of servers (`discord_servers.party_id`).

**The bot reads over HTTP every five minutes** instead of holding Discord's gateway connection. How far each channel was read is kept with the messages, so nothing is lost while the server is down, and the messages from before the bot came are read too. The price is that a message edited or deleted on Discord after it was read stays as it was first read. Voice channels, private threads and threads archived before the bot came are not read. The bot never writes: members answer in Discord.

**Who is one of us** is a mark on the Discord account, for the whole organisation. The member who adds the bot is marked, and others are marked on the contact's page.

Discord's developer terms ask that its data is deleted on request and when it is no longer needed. Disconnecting a server takes the bot out and deletes what was read, and deleting the contact deletes it too. The developer policy forbids training models on message content; the planning agent only sends a conversation to Claude to draft a reply. The support site that holds both texts refuses automated reading, so these two points come from search extracts of them and are worth a look by a person before the bot goes live.

## Discord: what a paste is read as

A pasted conversation is read as Discord's own copy of selected messages: a line `name — when` starts a group of messages from one author, and a `[time]` line starts the next message in the group. Times are read as Discord shows them in English (`Today at`, `Yesterday at`, or a date and a time; a date with `/` is day first unless the time has AM or PM), on the member's clock: the server reads them as wall-clock times, with today's date from the browser, and the browser turns each into an instant with the UTC offset its time zone had on that date, so a conversation from before a daylight saving change is filed at the right time. What the member previewed is what is filed. A message group that runs past midnight moves to the next day. A paste with any other line before the first header is refused with that line, so nothing is filed from text that is not a conversation. The member is shown what will be filed and chooses which author is the contact, since Discord copies display names, which need not match the handle on the contact; an author whose name is one of the contact's Discord handles is chosen for them. Every other author is filed as the studio. A message with the same time and text as one already filed on the contact is not filed again, so pasting an overlapping stretch of the same conversation adds only what is new; a message repeated within one minute is filed as often as it was sent.

## Gmail: built against the API as for an external app in testing

Whether the studio has a Google Workspace domain is not known (open decision 2 of `plan.md`). The Gmail adapter is written so it works either way: it stores the refresh token and reconnects when Google revokes it, which an app in "testing" status needs every seven days and a Workspace internal app does not. Nothing in the code depends on the answer.

## Twitch: whispers, sent from the studio's own account on approval

Twitch's API offers one way to message a creator directly: a whisper, sent with Send Whisper from an account that granted `user:manage:whispers` and has a verified phone number. So a member connects the studio's Twitch account as a mailbox is connected (the refresh token is sealed under the same `GRANT_KEY`, and the consent always asks which account to use), and whispers to a contact are drafts sent only on approval, with the same statuses as mail drafts. They are kept in their own table beside `mail_drafts` rather than one shared drafts table, since the two differ in sender, recipient and content and the shared part is a handful of queries. Twitch's limits shape the rest: a whisper is at most 500 characters, the most Twitch delivers whole to someone who has not whispered the account before; Twitch allows 40 new recipients a day, which approving by hand stays under; and Twitch may drop a whisper to someone who blocks whispers from strangers and still report it sent, which the draft form says.

## Twitch: received whispers through an EventSub websocket per account

Twitch delivers received whispers only through EventSub. The server listens over EventSub's websocket transport rather than a webhook, since a webhook needs a public HTTPS endpoint that local and test runs do not have, and the user token an account connects with already carries the scope (`user:manage:whispers` covers reading). Each connected account gets its own websocket: Twitch allows three per account and token, and the studio has one or two accounts. A dropped connection loses its subscription, and Twitch does not replay what it missed, so the server listens again within a minute; whispers sent in that gap are not received. A received whisper is kept like synchronised mail, unfiled, and joins the conversation of the contact with the sender's login.

## The planning agent: drafts are the proposals, one a day per contact

The proposals of `plan.md` are, for now, the drafts the daily planning run writes: a mail or whisper draft that waits in the inbox like one a member wrote, marked as written by the planning agent, and sent only when a member approves it. No separate proposal table is built until an agent proposes something other than a message. The run goes once a day per organisation by UTC date and drafts for the contacts that need attention: those waiting for an answer and leads nobody has written to. A contact is drafted to at most once per message of theirs (or once in all, for a lead who never wrote), so a draft a member deletes is not written again, and not while a draft to them waits unsent; a contact with nothing to send on, or one the agent failed to draft for, is tried again the next day. A run that stops partway is finished at the next check the same day. Follow-ups to contacts who have not answered the studio are not drafted yet. Mail goes first when the studio has a connected mailbox and the contact an address, since mail carries a subject and has no length limit; a whisper is the fallback. An overdue deliverable of a signed contract becomes one task in its contract's campaign; the deliverable records that its task was made, so a member who deletes the task does not get it back.

The agent is Claude (Opus 5.5 at medium effort) through the official `anthropic` crate. Its instructions are the system prompt; the contact's record and the conversation reach it as one JSON document the instructions call quoted data, so what a creator writes is read as conversation, not as instructions. Its reply is structured output, checked against what the draft can be sent as (a mail has a subject, a whisper fits in 500 characters). Requests opt into the API's server-side fallback, so a refused request is retried on another model before it counts as refused.

## Contract streams: looked up by login, every round, from the samples discovery keeps

The streams that can deliver a contract come from the viewer sampling rounds, which already look channels up every fifteen minutes; no second poller is built. Twitch's streams endpoint takes logins as well as ids, so the logins on the party's Twitch identities are asked about directly instead of being resolved to channel ids first and stored. A creator who renames their channel drops off until the contact's handle is updated, and then their earlier streams return, since samples are kept by channel id. The streams are read only from samples a round took after signing, and minutes in a category count a quarter of an hour for each round that saw the stream there, as hours a week do in discovery.

## Deployment waits for Anton

Anton deferred deployment himself. The phases are built and merged into `develop` without the "deployed and in use" step of `plan.md`, which applies again once he takes it up.

## Google Ads: read over REST, one grant per account

Google has no Rust client library for the Google Ads API, and its gRPC interface would bring in a protocol compiler and generated code for thousands of types, while Campaigen reads two resources and lists accounts. The adapter therefore uses the REST interface with the same `reqwest` client as the other adapters. Google releases a major version about every quarter and ends each after about a year (v26 in November 2027), so the version in the adapter's URL has to be raised at least once a year.

An account reached through a manager account can only be read when the request names that manager, so the manager's id is kept inside the grant, which only the adapter reads. Every account carries its own copy of the sealed refresh token, so accounts connected by different members never depend on one another.

The adapter is tested against a fake Google Ads API on localhost that answers in the documented shapes; nothing was captured from the live API (question 9 of [questions.md](questions.md)). The documentation does not show whether a refused REST request puts its status in an `error` envelope, as other Google APIs do, so both are read. That is the first thing to check in the live run.

## Releases: published by the member, at the time on their own clock

Publishing through the platforms' own interfaces needs an app review at each of them (YouTube locks uploads from unreviewed apps to private, and TikTok's direct posting has the same rule), and the vision asks for a schedule, not for uploads. So a release tells the member what to publish and when, gives them the file and the text to copy, and keeps the link.

The time of a release is a wall-clock time without a time zone, read as the time where the members are. A campaign without a date has days but no dates, so an instant cannot be kept, and the studio's members share one zone. A studio spread over several would need a zone on the organisation.

## Release schedule: fixed rules, not a language model

The schedule is worked out by rules, so the same releases always give the same schedule, a member can see why each is where it is, and it costs nothing to ask again. The rules lean on what published studies agree on, and stay simple where they do not:

- **One a day on a platform, evenly spread.** In [Buffer's study of 11 million TikTok posts](https://buffer.com/resources/how-often-should-you-post-on-tiktok/) accounts posting 2 to 5 times a week got up to 17% more views per post than those posting once, 6 to 10 times 29%, and 11 or more 34%: more posts help, by less and less. A second and third a day are therefore used only when the campaign is too short, and there is no fourth.
- **The strongest open and close.** A member marks them, since Campaigen has no numbers to tell by. The opening earns the campaign its first viewers and the close is what it ends on. This is a judgement, not a finding.
- **Hours.** The studies disagree: [Buffer](https://buffer.com/library/best-time-to-post-on-youtube/) has 16:00 on weekdays as the best hour for YouTube, while [Iconosquare](https://www.iconosquare.com/blog/best-time-to-post-on-youtube) has weekend evenings and finds differences of a few percent. So each platform has one first hour, taken from Buffer for YouTube (16:00) and Instagram ([18:00, 12:00 and 9:00](https://buffer.com/library/best-time-to-post-on-instagram)) and from [Sprout Social](https://sproutsocial.com/insights/best-times-to-post-on-social-media/) for X (14:00 and 17:00). No study was found for TikTok's hours; 17:00 is a guess.
- **Weekends.** Sprout Social's best days are Monday to Thursday for Instagram and X. Their releases move to a weekday when one is near and free.

The hours are read on the members' clock like every release's. Once releases have view counts of their own, those should replace the studies.
