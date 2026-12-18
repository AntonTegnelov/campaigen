# Campaigen vision

Campaigen is the marketing ERP for Parabel Game Studio. The studio markets its game, Aeriasong, with a short, intense campaign: many influencers to contact, many tasks to track, money spread across channels, and a steady stream of short videos. Campaigen keeps all of that in one place and does as much of the work as it can, leaving the humans to approve, adjust and decide.

Two people use it. Both see the same data and both work in it, from more than one device (a phone included, eventually).

A person can belong to several organisations and switch between them after signing in: Parabel Game Studio today, the company that will own Athenus later, Norclin if it takes off again. Each organisation's data is separate.

## Principles

- **A project planner at its core.** Everything else (contacts, budgets, videos, ads) hangs off campaigns, tasks and a schedule.
- **Heavily agentic, never unaccountable.** Agents plan the work, draft the messages, find the influencers and check the deliverables. A human approves anything that leaves the building, and every generated thing (a schedule, a budget split, a draft email) can be edited by hand.
- **One record per contact.** Every conversation with a creator, on any channel, is gathered into one knowledge record about that person.
- **Built narrow, designed wide.** The goal is a marketing ERP that can eventually manage all of a company's marketing, and it may slot into other systems the studio builds. Only what this document describes gets built; the design must not need a rewrite when the rest arrives (see the list in [plan.md](plan.md)).

## Planning and budgets

- Under the studio, Aeriasong is an indefinite umbrella, not a campaign: the time-bound campaigns sit under it in chronological order and may overlap. A campaign runs through phases (for example outreach, then launch) and holds groups of creators with their own terms (many small streamers signed for a small fee each and one large streamer on separate terms). Each level has its own criteria and its own budget. The structure itself is designed in [plan.md](plan.md).
- Dates are often not decided yet, and the date is set inside Campaigen when it is. Three cases must work:
  1. **Date known:** a real calendar schedule.
  2. **Duration known, no date** (for example four weeks): a best-guess schedule by campaign day (day 1, day 2, ...). Weekends and holidays should change how much gets posted, so the schedule is regenerated once the date is set.
  3. **Nothing known**, not even the length: Campaigen still helps as far as it can. Budgets can be allocated and influencers found, with less precise guidance.
- Budget allocation is a first-class feature: plan, commit and spend, tracked at every level.
- Tasks are planned by the AI ahead of time. Where a task is "reply to this person", the reply is already drafted and waits for a one-tap approval.

## Influencers

- **Discovery by criteria.** Example: Twitch streamers with 50 to 500 viewers who play roguelikes and have streamed at least a given number of hours per week over the last six months. Found through platform APIs where they exist, by scraping where they don't, and suggested for contact.
- **Pipeline.** Each influencer is tracked from the first email through negotiation to a signed contract, then through delivery.
- **Contracts and deliverables.** The terms (what to play, how, for how long, by when, for how much) are recorded, and an agent checks whether the influencer actually delivered (for example by reviewing the stream VOD) so nobody has to watch it.
- **All channels in one place.** Email, Discord, Twitch messages and any other channel feed the contact's record.

## Ads

- Google Ads spend (and similar platforms) is tracked and managed against the campaign budgets.

## Video module

Part of the same product, fully integrated. Its main job is making short-form video (YouTube Shorts, Instagram Reels) about the game easy to produce.

- **Cut-downs.** The studio has a very long video about the game's whole development. The module chops it into many shorts, adding subtitles or reframing where it helps. The content already exists; the AI edits it.
- **Dev-day stories.** A developer records a day of work on a problem (for example hours spent rebalancing a spell that was far too strong or far too weak), drops in the raw footage and writes a prompt describing what they did and why. The module produces a tightly edited video, 20 seconds to 4 minutes, that follows the developer's line of thought, shows the highlights and adds graphics that explain the concepts. This runs more or less autonomously.
- **Art stories.** The game's art is hand-drawn. A time lapse of a piece being drawn, the reasoning behind it, then the particle effects, lighting and shadows being added.
- **Human narration.** Narration is recorded by the two people, not an AI voice. The script is prepared in advance. An AI voice reads it first so the text is known to fit the time allotted; then the AI voice is dropped and a karaoke-style overlay with the same timings guides the human recording.
- **Release schedule.** Given many finished videos and a campaign window (say two specific weeks), the module proposes a release schedule that maximises the campaign's impact, and the humans can rearrange it.

## Operating constraints

- Hosted somewhere cheap.
- Video editing runs locally on the team's own machines; there is no paid render runner.
- The schedule, budgets and creator conversations (the most important data), plus finished videos, live behind a backend with a database and an object store.
- The project is private.
