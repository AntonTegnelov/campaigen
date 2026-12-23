# Campaigen plan

How Campaigen gets built from scratch to the product in [vision.md](vision.md). The earlier .NET CLI was an experiment; it is kept only on the `backup/old-main` and `backup/old-develop` branches, and nothing carries over except the name and the repository.

Decisions taken and decisions still open are listed at the end.

## Shape of the system

```
 phone / laptop browsers ──► web app (SPA, installable as a PWA)
                                   │ HTTPS, JSON
                                   ▼
                      ┌──────── server (Rust) ────────┐
                      │ API         auth (2 accounts)  │
                      │ jobs: channel sync, Twitch     │
                      │ polling, agents, schedulers    │
                      └───┬──────────────┬─────────────┘
                          │              │
                    Postgres         object store (videos, VOD clips,
                                         contract PDFs, thumbnails)
                          ▲
                          │ HTTPS: claim job, report progress, upload result
              local video worker (Rust, on a team machine; ffmpeg, whisper)
```

- **One server binary.** It serves the API and the built web app, and runs the background jobs (mail sync, Twitch polling, agent runs). Two users do not justify separate services.
- **Local video worker.** A second binary from the same workspace, run on a team member's machine. It claims video jobs from the server, reads the raw footage from local disk, renders locally, and uploads only the finished video, its metadata, and one small still of each proposed cut to choose by. Raw footage never leaves the machine.
- **Every external system behind a trait** owned by the domain: LLM, email, Twitch, Discord, Google Ads, object store, TTS, transcription. Tests use in-memory fakes through the same constructor; nothing in the suite talks to a live service.

### Stack

| Part | Choice | Why |
|---|---|---|
| Server | Rust, axum, sqlx, tokio | Long-running jobs and polling loops benefit from Rust's reliability; sqlx checks queries against the schema at compile time. |
| Database | Postgres | Relational data (campaigns, groups, contracts, ledger) with real constraints; `jsonb` for message payloads; full-text search for the contact knowledge record. |
| Web app | TypeScript, SvelteKit built as a static SPA | The bulk of the product is UI: tables, a drag-to-reschedule timeline, an approval inbox. The TypeScript ecosystem is far stronger there than Rust's web UI frameworks. API types are generated from the Rust types (`ts-rs`) so there is one source of truth. |
| Phone | The same web app installed as a PWA | Covers "work from the phone" without a second client. A native app only if a PWA proves insufficient. |
| Video worker | Rust, driving `ffmpeg` and `whisper.cpp` as subprocesses | Same workspace and domain types as the server. |
| LLM | Claude API | Agents use tool calls into the domain; prompts live in the adapter, not the domain. |

Rust for the server is the fitting choice. Rust for the web UI is not recommended: it would make the most UI-heavy part of the product the slowest to build.

### Hosting

- Server on one small always-on Fly.io machine: background jobs such as Twitch polling and mail sync need it awake, which rules out scale-to-zero platforms like Vercel for the backend.
- Postgres managed by Neon.
- Object store: Cloudflare R2 (no egress fees, which matters for video).
- Expected cost: a few euros a month plus LLM usage. Prices are checked when the account is created, not assumed here.

### Accounts and organisations

- A `User` is a person, identified by their Google sign-in. Signing in proves who someone is; it grants nothing by itself.
- An `Organisation` is a company whose marketing Campaigen runs (Parabel Game Studio, the company that will own Athenus, Norclin). A `Membership` links a user to an organisation. Only users with at least one membership can sign in.
- A session has one active organisation, and the user switches between their organisations from the web app. Every request is checked against the active organisation's membership before any data is read.
- Every table of organisation data carries the organisation id, and every query is scoped by it. Data never crosses organisations.
- Members of an organisation see everything in it; there are no roles yet. Memberships are managed from the server's command line until there is a reason for a screen.

## Scope rule

Build only what [vision.md](vision.md) describes. Design so that any other part of marketing can be added later as a new module without reshaping the existing ones. The list under "Kept in mind, not built" exists to test the design against, not as a backlog.

## Modules

The server is one binary, but its code is split into modules with one job each. A module owns its tables and exposes a Rust API; other modules use that API or react to its events, never its tables.

| Module | Owns |
|---|---|
| `accounts` | Organisations, users, memberships, sign-in and sessions |
| `planning` | Brands, campaigns, phases and groups, tasks, proposals and approvals, audit trail, domain events |
| `money` | Budgets, the spend ledger, typed money amounts |
| `contacts` | People and companies, their channel identities, pipeline stage, knowledge record |
| `channels` | Message sync and sending per channel (email, Twitch, Discord) |
| `contracts` | Contracts, deliverables, verification evidence |
| `discovery` | Search criteria, candidate creators, viewer sampling |
| `ads` | Ad platform accounts and their spend |
| `video` | Video sources, scripts, timings, renders |
| `schedule` | Placing anything (posts, outreach, ad flights, tasks) on a brand or campaign timeline |
| `agents` | Agent runs: they read through module APIs and write only proposals |

Adding a marketing area later means adding a module that owns its own tables, attaches to brands, campaigns, parties and the ledger, and listens to events. No existing module changes shape.

## Planning structure

The planning hierarchy uses typed levels, not one generic "project" nested to any depth. Each level has its own rules (an indefinite umbrella has no end date, a campaign has a window, a phase only exists inside a campaign), and a uniform tree would either ignore those rules or re-create them as checks on a "kind" field.

- **`Organisation`**: one company, such as Parabel Game Studio. Owns its brands, its parties (creators, agencies, platforms) and its ledger. Users take part through memberships (see Accounts and organisations).
- **`Brand`**: an indefinite subject of marketing with no end date, such as Aeriasong or the studio itself. It is the category that campaigns sit in, and it holds the always-on work that belongs to no campaign (evergreen shorts, a standing relationship with a creator who covers every update). Its timeline lays its campaigns out chronologically.
- **`Campaign`**: a time-bound push under one brand, with a goal, a budget and a window. Campaigns under a brand may overlap.
- **`Phase`**: the time axis inside a campaign. Ordered segments (for example outreach, announcement, launch weeks, tail), each defined by an offset and a length from the campaign start, so phases exist before the date does.
- **`Group`**: the "who" axis inside a campaign. A set of creators or channels with its own criteria and budget, for example forty small streamers at a small fee each, or one large streamer on separate terms.

Phases and groups are independent of each other: a group's deliverables fall in particular phases, and a phase involves several groups. A single tree would force one of these axes under the other, which is the main reason the structure is not one.

Where things attach:

- **Budget lines** attach to a brand (always-on spend), a campaign or a group. Totals roll up group, campaign, brand, organisation, and are computed, never stored.
- **Scheduled items** (posts, outreach, ad flights, tasks) attach to a brand or a campaign, optionally tagged with a phase and a group.
- **Contracts** attach to a campaign group. Parties belong to the organisation, since a relationship with a creator outlasts any one campaign.

### Timing with three levels of certainty

A campaign has an optional start date and an optional duration.

- **Date known:** phases and items resolve to calendar dates.
- **Duration known, no date:** phases and items keep their position relative to the campaign start (day 7, 14:00). The scheduler plans on an assumed typical week; when the date is set, it proposes a regenerated schedule that accounts for real weekends and holidays.
- **Nothing known:** phases are an ordered list without lengths, and items have no time position. Budgets, discovery and contacts work as usual.

On the brand timeline, dated campaigns sit on the calendar, duration-only campaigns are bars of known length in an unscheduled lane that can be ordered by hand, and campaigns with neither are listed beside it.

### Room to grow

If nesting turns out to be needed (say a festival appearance as a campaign inside the launch campaign), a campaign gains an optional parent campaign: one nullable column and a change to the rollup. A new kind of level gets its own type with its own rules. Turning a generic tree into typed levels later would be the expensive direction; this one is cheap.

## Domain model (first cut)

- **Human edits survive regeneration.** Every generated value records whether a human has edited or pinned it. A regenerated schedule or budget split arrives as a proposal showing what changes, and never moves a pinned item.
- **Money.** Amounts are integer minor units with a currency, never floats. Each amount carries its own currency (ad platforms may bill in another currency than the studio's), and totals are kept per currency; nothing is converted. The ledger is append-only (corrections are new entries that point at the entry they correct) and every entry names a counterparty, the brand, campaign or group it is charged to, a cost category, and the member who recorded it or the ad account it was read from. Cost categories are a fixed list in code (creator fees, advertising, production, tools and services, events, other), so each can later map onto an account in a chart of accounts. Budget lines hold planned amounts; committed and spent are derived from contracts and ledger entries.
- **Counterparties.** An influencer, an agency or an ad platform is a `Party` in `contacts`. The same party is who gets paid, so a future invoicing or bookkeeping module attaches to it instead of duplicating it. A ledger entry records its counterparty by name and, when the counterparty is one of the contacts, a reference to that party beside the name.
- **Parties and the pipeline.** A party is a person or a company and holds its addresses and handles per channel (email, Twitch, Discord, YouTube, other). An address or handle leads to one party only, so that a synced message can be filed under its sender without asking; the channel "other" is exempt, since it stands for many services. The pipeline is a fixed list of stages in code (lead, contacted, negotiating, signed, delivered, declined) and a party sits at one stage or is kept off the pipeline, as an ad platform is. The stage belongs to the party, not to a campaign: with one campaign at a time that is the whole picture, and a stage per campaign group can be added beside it when two campaigns court the same creator at once.
- **Contracts and deliverables as built.** A contract is a draft, signed or cancelled, and only a signed one commits its fee to its group's budget. A deliverable says what, optionally for how many minutes, and when it is due: on a date, on a campaign day, or not yet. It is pending, verified or missed, with the evidence as text until attachments exist. A party or a group with contracts cannot be deleted.
- **Messages as built.** A contact's conversation holds the messages logged by hand on its page (who logged it, on which channel, when, and the text) and the mail synchronised from the organisation's mailboxes. A Discord conversation is filed by pasting Discord's copy of it on the contact's page (see `decisions.md`). Logged messages go when their party is deleted; a party with contracts or recorded spend cannot be deleted at all.
- **Mail as built.** A mailbox is synchronised through the `Mailbox` trait in `channels::mail`: each fetched page of mail is kept in one transaction with the cursor after it, and a mail is kept once per mailbox by its provider id. Mail is not filed under a party when it arrives. A contact's conversation includes every mail whose participants (sender and recipients other than the mailbox itself) include one of the contact's email addresses, so mail from an address no contact has yet joins the conversation once a contact gets the address, and mail to several contacts shows for each. Synced mail cannot be deleted by hand. A server with a mail provider syncs every connected mailbox of every organisation once at start and then five minutes after each round ends, one mailbox after another; a mailbox that needs to be connected again is skipped, and a failing one is logged without stopping the others.
- **Mailbox connection as built.** A member connects a Gmail account from the Contacts page: the server sends them to Google's consent screen for reading and sending mail, and on their return keeps the mailbox with an opaque grant that only the mail provider reads. `GmailProvider` seals the refresh token with AES-256-GCM under `GRANT_KEY` before it is stored, so a copy of the database gives no access to the mailbox, and gets access tokens from it as needed. A consent that grants only one of the two scopes connects nothing. When Google stops accepting a mailbox's grant, a sync or send marks the mailbox as needing to be connected again, and the Contacts page says so; connecting the same account again replaces the grant and keeps the mailbox's mail and sync position. Without `GRANT_KEY` the server runs with `NoMailProvider` and says connecting is unavailable.
- **Twitch whispers as built.** A member connects the studio's Twitch account from the Contacts page, as a mailbox is connected: `HelixProvider` asks Twitch for `user:manage:whispers`, reads the account from Twitch's token validation and seals the refresh token under `GRANT_KEY`. A whisper to a contact is a draft from one of the organisation's Twitch accounts to one of the contact's Twitch logins, of at most 500 characters, sent only when a member approves it, with the same claim, statuses and rechecks as mail drafts. A sent whisper joins the conversation as an outbound Twitch message. The server listens on each connected account through Twitch's EventSub websocket, and a received whisper joins the conversation, and the search, of the contact with the sender's Twitch login, as mail does by address; a connection that ends is opened again within a minute. Twitch refusing the account's grant marks it as needing to be connected again. Without `TWITCH_CLIENT_ID`, `TWITCH_CLIENT_SECRET` and `GRANT_KEY`, the server runs with `NoTwitchProvider` and says connecting is unavailable.
- **Inbox as built.** The inbox page lists every mail draft and whisper of the organisation that is not sent, including those whose send failed or is unconfirmed, oldest first, each under its contact's name; a member approves, edits or deletes them there as on the contact's page.
- **What needs attention as built.** The inbox also shows reminders read from the state of every campaign without an LLM: contacts whose conversation, across every channel, ends with a message from them; leads nobody has written to; and pending deliverables of signed contracts due within a week or overdue. Only contacts followed through the pipeline count, so an ad platform's mail asks for nothing. A contact's conversation is one database view, `conversations`, which the contact's page reads too.
- **Discovery criteria as built.** A campaign group keeps, beside its free-text criteria, what its creators look like on Twitch: categories, stream languages, a range of average viewers and a minimum of hours streamed a week. Categories are found by name through a `StreamDirectory`, whose Helix implementation asks Twitch as the application with a client-credentials token, replaced when Twitch stops accepting it. Without `TWITCH_CLIENT_ID` and `TWITCH_CLIENT_SECRET` the criteria can still be kept, and searching says it is unavailable.
- **Viewer sampling as built.** Twitch's API has no viewer history, so every fifteen minutes the server records the live streams in each category some group's criteria name, most watched first, down to the lowest minimum of average viewers any of those groups sets, in the groups' languages when every one of them names some. The channels found are then followed by channel for 28 days after they were last found in such a category, whatever they stream. Each round looks for the channels it looked for longest ago, as many as its limit allows, whether they are live or not, and a channel's hours streamed a week are the share of those looks that found it live, times 168, so a round cut short or a server that was down does not skew them. Page limits per category and per round keep each round far inside Twitch's rate limit; each round starts one category further along, so a category the limit cuts off is read first a round later. The samples are public data about channels, shared by every organisation. Without `TWITCH_CLIENT_ID` and `TWITCH_CLIENT_SECRET` nothing is sampled, and the server says so when it starts.
- **Suggestions as built.** A group's page lists up to 100 channels sampling found streaming in one of its categories, in one of its languages, that stream at least its minimum hours a week, ranked by how far their average viewers lie outside its range relative to the bound they miss (inside it, more hours a week first). A channel's numbers come from every round it was seen live, whatever it streamed: the average and peak viewers, the hours a week, the share of those rounds in the group's categories, and when it was last seen; the page says since when, and for how many rounds, sampling has run. A channel whose Twitch login is on a contact shows that contact and its stage. "Add as lead" makes the channel a contact at stage lead, named as Twitch shows it and reached at its login; "Dismiss" leaves it out of that group's suggestions for good.
- **YouTube scanning as built.** A group's criteria also name YouTube search terms and a range of average views per video. Once a day, a day after the last scan started so a restart does not search again, the server searches each term (once, whatever its case) for the most viewed videos of the past week, two pages of 50 at most per term and 80 pages a scan, starting one term further along each scan. Each channel found is kept with the terms that found it, and for 28 days after it was last found it is refreshed once a day: its name, @handle and subscribers (none when hidden), and the views and spoken language of its ten latest uploads, through the `VideoDirectory` trait and its `YouTubeDirectory` adapter (see `decisions.md`). A video whose views are hidden is left out. Without `YOUTUBE_API_KEY` nothing is scanned, and the server says so when it starts.
- **YouTube suggestions as built.** Beside its Twitch suggestions, a group's page lists up to 100 YouTube channels one of its search terms found in the last 28 days (while the scan still refreshes them), ranked by how far the average views of their latest videos (up to ten, as of the last refresh) lie outside the group's views range relative to the bound they miss, then by most videos a week. Videos a week are the latest videos over the weeks since the oldest of them was published, counting at least one week. When the group names languages, a channel qualifies when one of its latest videos is spoken in one of them or none states a language. Each shows subscribers (or that they are hidden) and its last upload, and the page says since when, and for how many daily scans, YouTube has been scanned. A channel whose handle or id is on a contact shows that contact; "Add as lead" makes the channel a contact at stage lead reached at its @handle, or its channel id when it has none, and "Dismiss" leaves it out of that group's YouTube suggestions.
- **Contract streams as built.** A contract keeps when it was first signed, until it is no longer signed. While a signed contract has a deliverable pending, every sampling round looks up its party's Twitch logins, wherever they stream, and keeps each live look with Twitch's id for the broadcast and when it started. Under each signed contract the contracts page lists the party's broadcasts seen live since signing, latest first: when each started and was last seen live, the categories played for a quarter of an hour per round that saw it in them, and average and peak viewers.
- **YouTube deliverables as built.** A deliverable has a kind: a stream, checked by the minutes sampled on Twitch when it has a length; a video, checked on YouTube; or something else, which a member checks alone. Deliverables made before kinds existed are streams when they have a length and something else otherwise. While a signed contract has a video pending, the daily scan refreshes its party's YouTube channel first among those it refreshes, and keeps its latest uploads with their descriptions; a premiere or stream that has not aired yet, or is still live, is not read at all. The channel is the one a YouTube handle or channel id on the contact names; one no scan has met yet is asked for by that id or @handle (one unit of quota each). A contract's videos share its uploads since signing whose title or description names one of the group's search terms as whole words, in order and whatever the case: in the order they are due, each pending or verified one takes the earliest upload no earlier one took, from before the end of its due day, and a pending one that takes one is proposed in the inbox as delivered, with the video's title, link and the term it names, which confirming writes as evidence. Nothing is proposed as missed on YouTube, since the scan reads only a channel's ten latest uploads a day. Without search terms the scan does not run, and nothing is checked on YouTube.
- **Past broadcasts as built.** Each round asks Twitch for the past broadcasts of the channels of creators under a signed contract that have a stream since signing, seen in the last 7 days, without a past broadcast kept yet. Twitch lists a stream's past broadcast while it is still live, so a live stream is asked about every round until it is found, which lets evidence written mid-stream link to it. An ended stream (one the round did not see) is asked about once more and kept as having none if it is not found. This runs whether or not the contract still has pending deliverables. A failed ask is logged and asked again the next round without failing the round. Under a contract each stream links to its past broadcast and says until when Twitch keeps it at least (7 days from when it was made; longer for some channels), and each stretch in a category links to where it starts in the broadcast, a sampling period before the first round that saw it. The evidence a proposal writes links into the past broadcast where the minutes it counts begin.
- **Clipped evidence as built.** Confirming a deliverable as delivered by its streams leaves a clip waiting for each stream that counted, from a sampling period before the first round that counted to the last. Every 15 minutes the server clips the waiting clips whose past broadcast is known with yt-dlp (only that stretch, at no more than 480p) and keeps them in the object store, whose first implementation is a directory on the server's disk (`OBJECT_DIR`); R2 comes with deployment. A failed try is logged and tried again the next round, and after 8 failed tries the clip is lost with the reason. A clip is lost without a try when Twitch kept no past broadcast of its stream, or when none was found and no round has seen the stream for 7 days. Under a contract each clip says what it is of, and a kept one is watched from Campaigen itself; deleting a deliverable deletes its clips and their videos. Without `YT_DLP` the clips wait. Deliverables verified on YouTube keep no clip, since YouTube keeps uploads until the creator deletes them.
- **Ad accounts as built.** A member connects Google Ads from the Budget page, through the same consent screen and OAuth client as Gmail, asking for the scope `adwords`. One consent connects every active account the member's Google account reaches: those it opens directly, and the clients of the manager accounts among them; a manager account itself has no spend and is not kept. Each account is kept with its name, the currency it is billed in, and a grant sealed under `GRANT_KEY` that only the Google Ads adapter reads and that also names the manager an account is reached through. Connecting again renews the accounts reached and leaves the others. The `AdPlatform` trait reads what each of an account's ad campaigns cost per day, in millionths of its currency and in its time zone; `GoogleAds` reads it from the Google Ads API's REST interface (v26). Without `GRANT_KEY` the server runs with `NoAdPlatform` and says connecting is unavailable.
- **Ad spend as built.** The server reads each connected ad account once a day, and within a minute or so of connecting it or changing what one of its campaigns is charged to. A read learns the account's ad campaigns, which the Budget page lists; a member charges an ad campaign's cost to a brand, campaign or group from a day they choose (today unless they say otherwise, at most three years back), so spend already recorded by hand is not counted twice. The cost of each linked campaign's day, up to the day before, becomes a ledger entry: advertising, in the account's currency, with Google Ads as the counterparty, a party kept off the pipeline that comes with the organisation's first ad account. A read goes back to the last day read less 30 days, so an interruption of any length loses nothing and the days Google revised are found. A day has one original entry; a revised cost, also one that fell to nothing, corrects the day's newest entry for the difference and stays charged to what that entry was charged to, so changing a link moves only days not recorded yet, and recorded days are corrected also after their link changed or ended. An entry comes either from a member or from an ad account, and says which; one from an ad account is not corrected by hand, since the next read would undo it. A read that fails is tried again after a quarter of an hour, and an account Google no longer gives access to is marked as needing to be connected again. Costs come in millionths and are rounded to the currency's minor units. The budget overview counts these entries as spent per brand, campaign and group; budget lines have no cost category, so spend is not matched to single lines.
- **Ad budget changes as built.** Each read of an ad account also learns what every ad campaign may spend: an amount a day of its own, a budget marked as shared, which other ad campaigns can spend too, or an amount for its whole run. Campaigen changes only the first; for the others the Budget page says why not. A member proposes a new amount a day, with a reason, for an ad campaign charged to the plan, one change at a time. The change waits in the inbox and reaches Google Ads only when a member approves it: it is claimed before Google is called, so two approvals make it once, and the adapter first reads the budget as it is now. A budget that is no longer the one the change was proposed from is left alone and the change has to be proposed again; one that already is the new amount counts as changed, so a change Google did not confirm can safely be approved again. A refused or unconfirmed change stays in the inbox with the reason, and one that may have been made keeps saying so when trying it again fails. After every try the account is read again within a minute or so.
- **Ads within the plan as built.** The daily planning run compares, for every campaign that has an end and for each of its groups, what is left of the money planned with what its running ad campaigns would spend until the end on the daily budgets they have. What is left is what was planned, less what was spent, less the fees of signed contracts that were not paid to their contact yet, less a day's budget for every day whose ad cost has not been read. When the ads would spend over a tenth more than that, the run proposes lower budgets, each lowered in proportion, with the figures as the reason: first within each group, then within the campaign from what the groups' cuts leave. The proposals wait in the inbox like a member's, and the run proposes for the same ad campaign at most once a week, so one a member turned down does not return the next day. When nothing is left while ads still run, the inbox points that out instead, whatever kind of budget they have and whether or not the campaign has an end, since a budget cannot be zero and Campaigen does not pause ad campaigns. Money is compared per currency. An ad campaign runs while it is enabled and within its dates at Google, in an account Campaigen still has access to. Ads charged to a brand have no end to pace towards, and shared and whole-run budgets are not counted in what the ads would spend, since how much of them goes to one plan is not known. It is arithmetic, so it runs without the language model.
- **Video workers as built.** A member adds a worker on the Videos page by naming the computer it runs on, and gets its token, shown that once; the server keeps the token's hash. `campaigen-worker run` on that computer signs in with the token, which it sends only over HTTPS (or to its own machine), and can reach only the worker's routes. It asks for a job every ten seconds and does one at a time, of its own organisation: one for that worker, or one any worker can do. While it works it says so every 45 seconds. A job nothing was heard of for three minutes is given to the next worker that asks, also when that is the same one started again, and three claims in a row that come to nothing end the job as failed. A report names its claim, so one from an earlier try is refused, and a worker told so stops working on it. Removing a worker stops its token at once, returns a job others can do, and deletes jobs only it could do. The first job is to check which programs its computer has (`ffmpeg`, `ffprobe`, `whisper.cpp`), asked for when it is added and shown on the page. The types both sides exchange live in `crates/worker-api`, and the worker is built and tested on Linux and, when it can have changed, on Windows.
- **Video sources as built.** `campaigen-worker add <file> --brand <name>` registers a video on the worker's computer: its name, brand, length, size as shown (a phone video filmed upright is upright), frame rate and whether it has sound, read with `ffprobe`, and a hash of its content. The hash is of all of a small file, and of the size and 64 samples of a megabyte spread evenly over one larger than 64 MB, so a video of hours is registered in a second. The same content is the same video: added again after it was moved or renamed, or by another worker, it keeps its place in the list and is that worker's from then on. Where the file is stays in the worker's own folder on its computer. The Videos page lists the videos; forgetting one does not touch the file, and one whose worker was removed waits for a worker to add it again. A brand with videos cannot be deleted.
- **Transcripts as built.** On a video's page a member says which language is spoken (or leaves it to the transcriber) and has it transcribed by the worker that has it. The worker finds the file by its own list and checks its content hash first, so a video that was moved or changed fails the job with what to do. It takes the video ten minutes at a time: `ffmpeg` extracts the sound with five seconds more at each end, `whisper.cpp` tells the words with their times behind the `Transcriber` trait, and a word belongs to the stretch its middle is in, so none is lost or told twice at a seam. Where the video has no sound, silence is put in its place, and `whisper.cpp` finds speech with its voice model first; without that, words beside a pause were told up to five seconds from where they are said. A language left to the transcriber is settled by the first words and kept for the rest. What programs print when they fail stays in the log on the worker's computer, since it names files there. Each stretch is sent when it is done and kept in one transaction, only if it follows on what is kept; sent twice it counts once. A stretch kept starts the count of fruitless claims over, so a long job survives any number of interruptions, each costing at most the stretch it was on. A transcript that stopped goes on when asked for again in the same language or left to the transcriber, and starts over in another. The words are kept in lines, a new one after a pause, a sentence or 14 words, each word with its times. The page shows the lines with their moments, 300 at a time, and finds those that contain a text, whatever the case; a phrase that runs over two lines is not found. Only the text leaves the computer. Jobs about a video follow it to the worker that adds it again, and forgetting a video deletes its transcript.
- **Proposed cuts as built.** On the page of a video that is transcribed, a member has the transcript read for moments that work as shorts by themselves. The server reads it fifteen minutes at a time, with the ninety seconds before each window once more, and Claude, behind the `CutFinder` trait, answers with parts from the start of one line to the end of another, a title and why the part stands alone. The transcript reaches the model only as quoted data. The server keeps a part only if its lines are in the window, it is 15 to 60 seconds long and it overlaps no cut there is, declined ones included, so what was turned down does not come back. Each window's cuts are kept in one transaction with how far the search has come, so a restart or a failing model costs one window; a search the model fails at stops with the reason and goes on when a member asks. A member sees what is said in each cut, changes its title and its ends, which move to the nearest word (3 seconds to 3 minutes), and approves or declines it, or takes that back. Without `ANTHROPIC_API_KEY` no cuts are found, and asking says so.
- **Deliverable proposals as built.** A pending deliverable with a length, of a signed contract whose group names Twitch categories and whose party has a Twitch login, is proposed as delivered once it holds its minutes of the party's streams since signing in the group's categories, from before the end of its due day (UTC), counting a quarter of an hour for each sampling round that saw them there. A contract's deliverables share its streams: in the order they are due, each pending or verified one takes the earliest minutes no earlier one took. It is proposed as missed once it is overdue without its minutes, provided finished sampling rounds cover nine tenths of the time from signing to its due day, so a gap in sampling never reads as a creator who did not stream. Without a due date it is never proposed as missed. The proposals join the inbox's reminders with the minutes streamed and needed; confirming one sets the deliverable's status and adds the streams that counted to its evidence, after any a member wrote, and is refused when the streams no longer propose it or it is no longer pending. A deliverable the streams cannot check, such as one without a length or one whose group names no categories, stays for a member to set by hand.
- **Planning run as built.** Once a day per organisation the server runs the planning agent over what needs attention. It drafts a reply to each contact waiting for an answer and a first message to each lead nobody has written to (follow-ups to contacts who have not answered are not drafted yet), as a mail draft when a mailbox is connected and the contact has an address, otherwise as a whisper draft when a Twitch account is connected and the contact has a login. The drafts wait in the inbox, marked as written by the planning agent. Each overdue deliverable becomes a task in its contract's campaign. Without `ANTHROPIC_API_KEY` the run makes the tasks and drafts nothing, and the server says so when it starts.
- **Knowledge record as built.** A contact's record is its details, its notes and every message exchanged with it, shown together on the contact's page. One search covers the record of every contact in the organisation: names, addresses and handles, notes, logged messages and synced mail (once for each contact on the mail), best match first. It uses Postgres full-text search without stemming, since messages arrive in several languages.
- **Mail drafts as built.** Mail to a contact is written as a draft from one of the organisation's mailboxes to one of the contact's email addresses, and is sent only when a member approves it; the server enforces that, since nothing else in it sends mail. Approval checks that the recipient is still one of the contact's addresses, then moves the draft to sending in one conditional update before the provider is called, so one approval sends it once however often it is clicked; the send runs in its own task, so a closed browser tab cannot cut it short. A send the provider refused leaves the draft "not sent" with the reason; a send the provider did not confirm leaves it "may have been sent", and sending it again is an explicit choice. A draft that is not sent can always be deleted, which never sends anything. A sent draft joins the conversation at once, and the next sync keeps that mail once. A server started without a mail provider uses `NoMailProvider`, whose every send fails, saying so.
- **Tasks and proposals.** A `Task` has a due position (date or relative day), an assignee and links to any entity. A `Proposal` is an agent's prepared action (a drafted email, a schedule change, a budget split) awaiting approval.
- **Messages.** One row per inbound or outbound message on any channel, linked to a party.
- **Contracts.** Party, campaign group, fee, terms, and `Deliverable` rows (what, how long, by when) each with a verification status and evidence.
- **Videos.** Source, script, timings, renders; placed on the timeline by `schedule` like anything else.
- **Attachments.** Files (contract PDFs, invoices, renders) are stored in the object store and linked to any entity.

## Integration seams

Campaigen will likely be connected to other systems the studio builds or buys. Three seams keep that cheap without building any integration now:

- **Domain events.** Each state change that matters (contract signed, ledger entry added, deliverable verified, video published) is written to an event table in the same database transaction as the change (an outbox). Today the agents and the UI consume it; a later bookkeeping sync or webhook is just another consumer.
- **External references.** Any entity can carry references to the same thing in another system (a Fortnox supplier number, a Twitch user id, a Google Ads campaign id) through one shared table, instead of a column per system.
- **A versioned HTTP API.** The web app uses the same documented API (`/api/v1`, OpenAPI generated from the Rust types) that another system would.

## Kept in mind, not built

Areas a marketing ERP may cover later. None are built now; each was checked against the design above, and the right column says what keeps it addable.

| Area | What keeps it open |
|---|---|
| Bookkeeping sync (Fortnox or whichever system the studio picks) | Append-only ledger with typed money, cost categories that map onto a chart of accounts, parties as suppliers, attachments for receipts, events, external references |
| Invoices from and payouts to creators | Parties, contracts, ledger, attachments |
| VAT and tax handling | Ledger entries keep net amount, currency and party country; tax fields are added in the bookkeeping module |
| Social media publishing and analytics (YouTube, TikTok, Instagram, X) | `schedule` places posts; publishing and metrics are a new channel module |
| More ad platforms (Meta, TikTok, Reddit) | `ads` is built around a platform trait, with Google as the first implementation |
| Store page and wishlist analytics (Steam) | New metrics module keyed to brands and campaigns |
| Attribution (UTM links, creator-specific links or codes) | Links attach to parties and contracts |
| Game key distribution to creators and press | New module attached to parties and contracts |
| Press and PR outreach | Parties are not limited to creators; pipeline stages are per kind |
| Email newsletters and mailing lists | New module; contacts already hold email identities |
| Community management (the studio's own Discord and forums) | Channel adapters are reusable |
| Events and festivals (e.g. Steam Next Fest) | A campaign, or a campaign inside the launch campaign using the optional parent |
| Asset library and brand kit | Attachments and the object store |
| Reporting dashboards across brands and campaigns | Rollups and events already exist |
| More users, roles and permissions | Users are records from the start, and every write is audited with its author |
| Budget pacing per phase | Budget lines gain an optional phase |
| Contract templates and e-signing | Contracts hold structured terms and attachments |

## Personal data

Contacts are real people, so their data falls under GDPR. Each party's data (messages, knowledge record, evidence) must be exportable and deletable as a whole, which the module ownership above makes straightforward. Real contact data never enters the repository or the test fixtures.

## Agents and safety

Agents read freely and act only through proposals. Sending a message, signing a contract, changing a budget or posting a video always goes through a human approval in the inbox.

This is a security control, not a formality: inbound messages from creators are untrusted text that an agent reads, so a creator's email can contain instructions aimed at the agent. Agent tools therefore never send, pay or commit directly; the approval step is enforced in the server, not in the prompt.

## Integration realities

Found while planning; they shape the phases.

- **Twitch.** The official API gives live streams (current viewers, game, title), past VODs and channel info, but no viewer history. The "50 to 500 average viewers over six months" criterion needs a third-party statistics source (TwitchTracker, SullyGnome, Streams Charts; paid API or scraping, terms to check) or Campaigen's own sampling, which only covers the period since sampling started. Start sampling early.
- **Deliverable checks on Twitch are cheap without watching video.** Polling the creator's live stream during the contract window records which game they played and for how long. VOD review (transcript and sampled frames, checked by the LLM against the terms) is the second step, for terms like "showed the store page". Twitch deletes VODs after 7 to 60 days, so evidence is clipped and kept when checked.
- **Discord.** A bot only sees servers it is in and DMs sent to the bot itself. Reading a person's own DMs needs a self-bot, which breaks Discord's terms and risks the account. Options: talk to creators through a studio bot, or forward and paste conversations in by hand.
- **Email.** Gmail API for read and send. A Google OAuth app in "testing" status has refresh tokens that expire after 7 days; a Google Workspace domain (internal app) or app verification avoids that.
- **Google Ads.** The Ads API reads production accounts only once the Google Cloud project has at least Explorer access (question 9 of [questions.md](questions.md)); reading spend comes before managing it.

## Phases

Each phase ends deployed and in use.

0. **Foundation.** Rust workspace, SvelteKit app, Postgres migrations, CI (format, clippy with warnings as errors, tests, type check), deploy pipeline, Google sign-in, organisations, memberships and switching between organisations.
1. **Planner and budgets.** Organisation, brands, campaigns, phases and groups; tasks; dated, duration-only and undated campaigns; budget lines and the ledger; a timeline view where items can be dragged and pinned.
2. **Contacts and contracts.** Parties, pipeline board, contracts and deliverables, manual message logging.
3. **Channels.** Gmail sync and send (with approval), Twitch messaging, the Discord approach chosen above. Per-contact knowledge record.
4. **Agent inbox.** Daily planning run that turns the state of every campaign into tasks with prepared proposals: reply drafts, follow-ups, reminders.
5. **Discovery.** Criteria search over Twitch (and later YouTube), own viewer sampling, ranked suggestions that turn into contacts.
6. **Deliverable verification.** Live-stream tracking during contract windows, then VOD review with clipped evidence.
7. **Ads.** Read Google Ads spend into the ledger, then budget changes as approved proposals.
8. **Video, cut-downs.** Worker binary; transcribe the long development video, propose segments, render vertical shorts with subtitles, upload for review.
9. **Video, narration.** Script, AI guide voice for timing, karaoke overlay, record human narration in the browser, mix.
10. **Video, dev-day and art stories.** Footage plus prompt to an edit plan, highlight selection, compression of hours into seconds to minutes, explanatory graphics. The graphics approach is decided at the start of this phase.
11. **Release scheduling.** Propose a posting schedule for a campaign window from the finished videos; editable on the timeline.

## Decided

- Stack: Rust server and video worker, SvelteKit web app as a PWA.
- Hosting: Fly.io, Neon Postgres, Cloudflare R2.
- No license file: the code is all rights reserved.
- The campaign date is set inside Campaigen when known; development does not depend on it, so the phases keep the order above.

## Open decisions

1. Discord: studio bot or manual import (needed by phase 3).
2. Whether the studio has a Google Workspace domain (affects Gmail integration in phase 3).
