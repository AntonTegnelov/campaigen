# Campaigen plan

How Campaigen gets built from scratch to the product in [vision.md](vision.md). The earlier .NET CLI was an experiment and is gone; nothing carries over except the name and the repository.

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

## Domain model (first cut)

- `Studio` 1─* `Game` 1─* `Campaign` 1─* `Group`. Campaigns have a date window and may overlap. Every level has a budget and criteria.
- `Budget` lines with three amounts: planned, committed (signed contracts, booked ads) and spent (ledger entries). Rollups are computed, never stored.
- `Task`: title, due date, assignee, links to any entity, and an optional `Proposal` (an agent's prepared action, such as a drafted email, waiting for approval).
- `Contact` (a creator) with `Channel` identities (email address, Twitch login, Discord user, YouTube channel), a pipeline stage (found, contacted, negotiating, signed, delivering, delivered, closed) and a `KnowledgeRecord` summarised from all messages.
- `Message`: one row per inbound or outbound message on any channel, linked to a contact.
- `Contract`: contact, group, fee, terms, and `Deliverable` rows (what, how long, by when) each with a verification status and evidence.
- `Video`: source, script, timings, renders, and `ScheduleSlot` rows placing it on a platform at a time within a campaign.
- Every agent-generated value carries who or what produced it and whether a human has edited it, so a regenerated schedule never silently overwrites a manual change.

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

Each phase ends deployed and in use. The order below assumes the campaign is a while away; if it is close, see the open decisions.

0. **Foundation.** Remove the old app. Rust workspace (server, worker, domain), SvelteKit app, Postgres migrations, CI (format, clippy with warnings as errors, tests, type check), deploy pipeline, Google sign-in for the two accounts.
1. **Planner and budgets.** Studio, games, campaigns, groups; tasks; budget lines with planned, committed and spent; a timeline view where items can be dragged.
2. **Contacts and contracts.** Creator records, pipeline board, contracts and deliverables, manual message logging.
3. **Channels.** Gmail sync and send (with approval), Twitch messaging, the Discord approach chosen above. Per-contact knowledge record.
4. **Agent inbox.** Daily planning run that turns the state of every campaign into tasks with prepared proposals: reply drafts, follow-ups, reminders.
5. **Discovery.** Criteria search over Twitch (and later YouTube), own viewer sampling, ranked suggestions that turn into contacts.
6. **Deliverable verification.** Live-stream tracking during contract windows, then VOD review with clipped evidence.
7. **Ads.** Read Google Ads spend into the ledger, then budget changes as approved proposals.
8. **Video, cut-downs.** Worker binary; transcribe the long development video, propose segments, render vertical shorts with subtitles, upload for review.
9. **Video, narration.** Script, AI guide voice for timing, karaoke overlay, record human narration in the browser, mix.
10. **Video, dev-day and art stories.** Footage plus prompt to an edit plan, highlight selection, compression of hours into seconds to minutes, explanatory graphics. The graphics approach is decided at the start of this phase.
11. **Release scheduling.** Propose a posting schedule for a campaign window from the finished videos; editable on the timeline.

## Open decisions

1. The game's name (for the docs and the seed data).
2. When the campaign starts. If it is close, the useful order is probably contacts and channels before budgets, and video cut-downs early.
3. Hosting: Fly.io or Hetzner, and managed Postgres or not.
4. Discord: studio bot or manual import.
5. Whether the studio has a Google Workspace domain (affects Gmail integration).
6. The repository is under the MIT license, which fits poorly with a private project; replace it with an all-rights-reserved notice, or keep it.
