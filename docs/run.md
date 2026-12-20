# Campaigen run protocol

How an agent builds Campaigen towards [vision.md](vision.md) without stopping after each piece. The queue is at the end of this file; [plan.md](plan.md) holds the architecture and the phases the queue comes from. Choices are logged in [decisions.md](decisions.md), and questions for Anton in [questions.md](questions.md).

## Kickoff prompt

Start a run by giving an agent this prompt:

```text
You are building Campaigen, the marketing ERP for Parabel Game Studio, from its plan, without stopping until the queue is empty.

The repository is https://github.com/AntonTegnelov/campaigen, checked out wherever you are given it. Start by reading README.md, docs/vision.md, docs/plan.md, docs/decisions.md, docs/questions.md and then docs/run.md, which is your queue and your run protocol. Follow its "How to run" section exactly.

Find out where you are running before anything else, as "Where the agent runs" says, and record what this machine can and cannot verify.

Work the tasks in the queue of docs/run.md from the top, one pull request each, through the full delivery flow: a feature branch from develop, tests first, atomic verified commits, cargo fmt, clippy with warnings as errors, cargo test, pnpm lint, pnpm check and pnpm build all clean, the task deleted from the queue in the same pull request, a pull request to develop, one claude-review pass, a merge commit, the issues updated, the branch cleaned up. Then take the next task at once. If you find a branch or pull request for the first task already, an earlier run stopped inside it: continue it.

Never pause to ask Anton, and never wait for an answer. Where a decision comes up, take the one you think is best and that Anton would want, record it in docs/decisions.md, and continue. Where something truly needs Anton (an account, a credential, a choice only he can make), record it in docs/questions.md with the default you take, list it in your final report for the central list, and continue on that default with everything else. Read questions.md before every task and apply what Anton has answered. When something cannot be verified on this machine (a live third-party service, a real account), never skip it and never pretend it passed: verify everything up to that boundary against fakes and saved fixtures, log what awaits Anton, and continue. When a document turns out wrong, fix it in the same pull request.

Never deploy, promote develop to main, share the app, make the repository public, or send anything to a real creator, mailbox or third-party account.

You are done when the definition of done in docs/run.md holds. Then update the "Where the run stands" section of docs/run.md as the run's summary, merge it, and stop.
```

## How to run

1. **Before each task:** `git fetch`, read `questions.md` for answers, and check open pull requests and branches for the task. An existing branch for it is continued, not restarted.
2. **One task, one pull request.** Branch from `develop`, write the test that pins the task's contract first, then the code. Commit small and push often.
3. **Checks before the pull request is ready**, the same steps `.github/workflows/ci.yml` runs, with `RUSTFLAGS=-D warnings`:
   - `cargo fmt --all --check`
   - `sqlx migrate run --source crates/server/migrations`
   - `cargo clippy --locked --all-targets`
   - `rm -rf web/src/lib/api/generated && cargo test --locked`, then `git status --porcelain -- web/src/lib/api/generated` is empty
   - `cargo sqlx prepare --workspace -- --locked --all-targets`, then `git status --porcelain -- .sqlx` is empty
   - in `web`: `pnpm install --frozen-lockfile`, `pnpm lint`, `pnpm check`, `pnpm test`, `pnpm build`

   A change to the web app is also looked at in a headless browser, not only type-checked.
4. **Review:** run `claude-review <number>` once, decide each finding once (fix, issue, or decline), reply to each.
5. **Merge** into `develop` with a merge commit, close or comment on the issues, delete the branch.
6. **Next task at once.** No pause between tasks.

## Where the agent runs

The usual place is the `campaigen` container: Debian, toolchains from `mise.toml`, a local Postgres with the role `campaigen`, a per-repo GitHub token, outbound internet only. It has no credentials for Google, Twitch, Discord or any other third-party service, and none are to be fetched. So:

- Everything that talks to a third party sits behind a trait with an in-memory fake (see [plan.md](plan.md)). The domain, the API and the web app are verified end to end against the fakes.
- An adapter for a real service is tested against saved, sanitised fixtures of the service's documented responses. Its first live run waits for Anton's credentials and is listed in `questions.md`.

## GitHub and CI

GitHub Actions does not run on this account, so the checks in "How to run" are run locally and their result is stated in the pull request. If GitHub itself is unreachable, keep committing locally, retry later in the run, and do not stop.

## When the environment gets in the way

On a killed process, `ENOSPC` or I/O errors, check `df -h /` and `free -m` first. Run one heavy build at a time. If the disk is full, say so in the report; never delete data to make room.

## When a task cannot be finished as written

If a task needs something only Anton can give, build everything up to that boundary, record the rest in `questions.md`, merge what is verified, and move on. If a task turns out to be wrong for the vision, fix the task and log the decision in `decisions.md`.

## Definition of done

- Every phase in `plan.md` is split into the queue and worked through, and the queue is empty.
- Every task is merged into `develop`, or is blocked only on something listed in `questions.md`.
- The full suite and every check in "How to run" pass on `develop`.
- README, `plan.md` and this file describe the code as it is.

Deployment is not part of the definition of done: Anton has deferred it, so "each phase ends deployed and in use" in `plan.md` applies once he takes it up again.

## Queue

Phase 5 of [plan.md](plan.md), discovery, split into pull-request-sized tasks. Take them from the top.

1. **Discovery criteria on a group.** A campaign group gains Twitch criteria beside its free-text criteria: game categories, stream languages, a range of average viewers and a minimum of hours streamed per week, the criteria of `vision.md`. Categories are chosen by name through Twitch's category search, behind a `StreamDirectory` trait in the domain's terms, with a Helix adapter that authenticates as the application (client credentials from `TWITCH_CLIENT_ID` and `TWITCH_CLIENT_SECRET`) and a fake for the tests. The group's page edits them. Without the Twitch application, criteria can still be kept, and category search says it is unavailable.
2. **Viewer sampling.** Twitch's API has no viewer history, so the server keeps its own: every fifteen minutes it records the live streams in every category named in any group's criteria (channel, login, viewers, language, title, category, time) through Helix's stream listing. Twitch lists the most watched streams first, so it pages through a category until the viewer counts fall below the lowest minimum any group sets for that category, with a ceiling on the pages per round that keeps the polling far inside Twitch's rate limit. The channels found that way are then also sampled by channel, whatever they stream, so their hours streamed per week are known and not only their time in the studio's categories. Tested against a fake Helix; without the Twitch application nothing is sampled, and the server says so.
3. **Ranked suggestions that turn into contacts.** A group's page lists the channels sampled in its categories and languages, that meet its minimum hours per week, ranked by how well their average viewers over the sampled period fit the group's range, with the average and peak viewers, hours streamed per week, the share of them in the group's categories and when last seen, and how long sampling has run so the numbers can be judged. A channel that is already a contact is shown as one. "Add as lead" makes a contact at stage lead with the channel's Twitch login; "dismiss" hides the channel from that group's suggestions.
4. **YouTube channels in discovery.** The same criteria, sampling and suggestions for YouTube channels, through the YouTube Data API behind the same trait or one beside it, decided when the task starts. It needs a YouTube Data API key (question 7 of `questions.md`); until then it is built and tested against a fake.

When the queue is empty, splitting the next phase of `plan.md` into tasks here is the next task, and the run continues.

## Where the run stands

Phases 0, 1 and 2 are merged. Of phase 3, the knowledge record (search over contacts and their conversations) and inbound mail sync behind the `Mailbox` trait, with mail in the search, outbound mail sent only on approval, the Gmail mailbox client (fetch and send, tested against a fake Gmail API), connecting a Gmail account through Google's consent with its refresh token sealed, the server syncing every connected mailbox every five minutes (tested against a fake Google; the live run waits for Anton), Discord conversations pasted on a contact's page, and Twitch whispers (sent from a connected account on approval, and received through EventSub) are merged, which completes phase 3. Phase 4 is merged: the inbox of every draft awaiting a decision, the reminders of what needs attention, and the daily planning run in which the planning agent drafts replies and first messages for approval (live once Anton provides `ANTHROPIC_API_KEY`).
