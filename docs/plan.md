# Campaigen plan

How Campaigen gets built from scratch to the product in [vision.md](vision.md). The earlier .NET CLI was an experiment; it is kept only on the `backup/old-main` and `backup/old-develop` branches, and nothing carries over except the name and the repository.

Decisions still open are listed at the end. Where this plan recommends something, the recommendation stands until one of those decisions changes it.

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
- **Local video worker.** A second binary from the same workspace, run on a team member's machine. It claims video jobs from the server, reads the raw footage from local disk, renders locally, and uploads only the finished video and its metadata. Raw footage never leaves the machine.
- **Every external system behind a trait** owned by the domain: LLM, email, Twitch, Discord, Google Ads, object store, TTS, transcription. Tests use in-memory fakes through the same constructor; nothing in the suite talks to a live service.

### Stack (recommended)

| Part | Choice | Why |
|---|---|---|
| Server | Rust, axum, sqlx, tokio | Long-running jobs and polling loops benefit from Rust's reliability; sqlx checks queries against the schema at compile time. |
| Database | Postgres | Relational data (campaigns, groups, contracts, ledger) with real constraints; `jsonb` for message payloads; full-text search for the contact knowledge record. |
| Web app | TypeScript, SvelteKit built as a static SPA | The bulk of the product is UI: tables, a drag-to-reschedule timeline, an approval inbox. The TypeScript ecosystem is far stronger there than Rust's web UI frameworks. API types are generated from the Rust types (`ts-rs`) so there is one source of truth. |
| Phone | The same web app installed as a PWA | Covers "work from the phone" without a second client. A native app only if a PWA proves insufficient. |
| Video worker | Rust, driving `ffmpeg` and `whisper.cpp` as subprocesses | Same workspace and domain types as the server. |
| LLM | Claude API | Agents use tool calls into the domain; prompts live in the adapter, not the domain. |

Rust for the server is the fitting choice. Rust for the web UI is not recommended: it would make the most UI-heavy part of the product the slowest to build.

### Hosting (recommended, cheap)

- Server on one small always-on machine (Fly.io or a Hetzner VM): background jobs such as Twitch polling and mail sync need it awake, which rules out scale-to-zero platforms like Vercel for the backend.
- Postgres managed (Neon) or on the same VM with nightly dumps to the object store.
- Object store: Cloudflare R2 (no egress fees, which matters for video).
- Expected cost: a few euros a month plus LLM usage. Prices are checked when the account is created, not assumed here.

### Auth

Google sign-in, allowed for exactly the two team accounts. Both users see everything; there are no roles.

## Scope rule

Build only what [vision.md](vision.md) describes. Design so that any other part of marketing can be added later as a new module without reshaping the existing ones. The list under "Kept in mind, not built" exists to test the design against, not as a backlog.

## Modules

The server is one binary, but its code is split into modules with one job each. A module owns its tables and exposes a Rust API; other modules use that API or react to its events, never its tables.

| Module | Owns |
|---|---|
| `core` | Organisation, the project tree, users, tasks, proposals and approvals, audit trail, domain events |
| `money` | Budgets, the spend ledger, typed money amounts |
| `contacts` | People and companies, their channel identities, pipeline stage, knowledge record |
| `channels` | Message sync and sending per channel (email, Twitch, Discord) |
| `contracts` | Contracts, deliverables, verification evidence |
| `discovery` | Search criteria, candidate creators, viewer sampling |
| `ads` | Ad platform accounts and their spend |
| `video` | Video sources, scripts, timings, renders |
| `schedule` | Placing anything (posts, outreach, ad flights, tasks) on a project timeline |
| `agents` | Agent runs: they read through module APIs and write only proposals |

Adding a marketing area later means adding a module that owns its own tables, attaches to projects, contacts and the ledger, and listens to events. No existing module changes shape.

## Domain model (first cut)

- **Organisation and project tree.** One `Organisation` (Parabel Game Studio) at the root, then `Project` nodes nested to any depth: Aeriasong, its launch campaign, the groups inside that campaign. A node has a kind (product, campaign, group, or another kind added later) which only changes how it is shown and which agent help applies; the structure itself is uniform. Budgets, criteria and schedules attach to any node, and rollups go up the tree.
- **Timing with three levels of certainty.** A project has an optional start date and an optional duration. Scheduled items store their position relative to the project's start (day 7, 14:00) and are resolved to calendar dates only when the start date is known. With no date, the scheduler plans on an assumed typical week; once the date is set, it proposes a regenerated schedule that accounts for real weekends and holidays. With no duration either, items have no time position, and the parts that don't need one (budgets, discovery, contacts) work as usual.
- **Human edits survive regeneration.** Every generated value records whether a human has edited or pinned it. A regenerated schedule or budget split arrives as a proposal showing what changes, and never moves a pinned item.
- **Money.** Amounts are integer minor units with a currency, never floats. The ledger is append-only (corrections are new entries) and every entry names a counterparty, a project node and a cost category. Budget lines hold planned amounts; committed and spent are derived from contracts and ledger entries.
- **Counterparties.** An influencer, an agency or an ad platform is an `Party` in `contacts`. The same party is who gets paid, so a future invoicing or bookkeeping module attaches to it instead of duplicating it.
- **Tasks and proposals.** A `Task` has a due position (date or relative day), an assignee and links to any entity. A `Proposal` is an agent's prepared action (a drafted email, a schedule change, a budget split) awaiting approval.
- **Messages.** One row per inbound or outbound message on any channel, linked to a party.
- **Contracts.** Party, project node, fee, terms, and `Deliverable` rows (what, how long, by when) each with a verification status and evidence.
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
| Store page and wishlist analytics (Steam) | New metrics module keyed to project nodes |
| Attribution (UTM links, creator-specific links or codes) | Links attach to parties and contracts |
| Game key distribution to creators and press | New module attached to parties and contracts |
| Press and PR outreach | Parties are not limited to creators; pipeline stages are per kind |
| Email newsletters and mailing lists | New module; contacts already hold email identities |
| Community management (the studio's own Discord and forums) | Channel adapters are reusable |
| Events and festivals (e.g. Steam Next Fest) | A project kind with a date window |
| Asset library and brand kit | Attachments and the object store |
| Reporting dashboards across projects | Rollups and events already exist |
| More users, roles and permissions | Users are records from the start, and every write is audited with its author |
| More than one organisation | The organisation is a real row at the root of the tree |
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
- **Google Ads.** The Ads API needs a developer token approved by Google; reading spend comes before managing it.

## Phases

Each phase ends deployed and in use.

0. **Foundation.** Rust workspace (server, worker, domain), SvelteKit app, Postgres migrations, CI (format, clippy with warnings as errors, tests, type check), deploy pipeline, Google sign-in for the two accounts.
1. **Planner and budgets.** Organisation and project tree; tasks; dated, duration-only and undated projects; budget lines and the ledger; a timeline view where items can be dragged and pinned.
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

- Stack as recommended above: Rust server and video worker, SvelteKit web app as a PWA.
- Hosting: Fly.io, Neon Postgres, Cloudflare R2.
- The campaign date is set inside Campaigen when known; development does not depend on it, so the phases keep the order above.

## Open decisions

1. Discord: studio bot or manual import (needed by phase 3).
2. Whether the studio has a Google Workspace domain (affects Gmail integration in phase 3).
