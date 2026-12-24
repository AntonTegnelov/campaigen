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
   Then check the build directory with `du -sm "${CARGO_TARGET_DIR:-target}"`. Cargo never deletes the builds of earlier dependency versions; a current one is about 3 GB. Above 10000 (10 GB), and with no cargo or test program running in any session, run `cargo clean`. The next build then compiles everything once.
1. **One task, one pull request.** Branch from `develop`, write the test that pins the task's contract first, then the code. Commit small and push often.
2. **Checks before the pull request is ready**, the same steps `.github/workflows/ci.yml` runs, with `RUSTFLAGS=-D warnings`:
   - `cargo fmt --all --check`
   - `sqlx migrate run --source crates/server/migrations`
   - `cargo clippy --locked --all-targets`
   - `rm -rf web/src/lib/api/generated && cargo test --locked`, then `git status --porcelain -- web/src/lib/api/generated` is empty
   - `cargo sqlx prepare --workspace -- --locked --all-targets`, then `git status --porcelain -- .sqlx` is empty
   - in `web`: `pnpm install --frozen-lockfile`, `pnpm lint`, `pnpm check`, `pnpm test`, `pnpm build`

   Each integration test makes its own database, which is slow when the container's disk is busy. A second Postgres with its data in `/dev/shm` and `fsync=off` runs all of them in seconds; point only the test program at it, so nothing is rebuilt:
   `cargo test --locked --config 'target.x86_64-unknown-linux-gnu.runner=["env","DATABASE_URL=<its URL>"]'`. One file's tests: `cargo test --test integration clips::`. On such a disk the library tests are slow too, since they write the web app's types one small file at a time: with `TS_RS_EXPORT_DIR` set to a new folder in `/dev/shm` they write there, and the files that differ are copied to `web/src/lib/api/generated`. `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=0` keep the compiler from writing gigabytes no test needs; without them a build has stood still there for hours.

   A change to the web app is also looked at in a headless browser, not only type-checked.
3. **Review:** run `claude-review <number>` once, decide each finding once (fix, issue, or decline), reply to each.
4. **Merge** into `develop` with a merge commit, close or comment on the issues, delete the branch.
6. **Next task at once.** No pause between tasks.

## Where the agent runs

The usual place is the `campaigen` container: Debian, toolchains from `mise.toml`, a local Postgres with the role `campaigen`, Debian's `ffmpeg` package, which the worker's tests need, a per-repo GitHub token, outbound internet only. It has no credentials for Google, Twitch, Discord or any other third-party service, and none are to be fetched. So:

- Everything that talks to a third party sits behind a trait with an in-memory fake (see [plan.md](plan.md)). The domain, the API and the web app are verified end to end against the fakes.
- An adapter for a real service is tested against saved, sanitised fixtures of the service's documented responses. Its first live run waits for Anton's credentials and is listed in `questions.md`.

## GitHub and CI

GitHub Actions runs `.github/workflows/ci.yml` on every pull request and on `develop`: every check in "How to run" except the headless browser look, in about six minutes. A pull request is merged only when `gh pr checks <number>` passes on its last commit; read a failure with `gh run view --log-failed`. If GitHub itself is unreachable, keep committing locally, retry later in the run, and do not stop.

## When the environment gets in the way

On a killed process, `ENOSPC` or I/O errors, check `df -h /` and `free -m` first. Run one heavy build at a time. If the disk is full, say so in the report; never delete data to make room. The build directory is not data: `cargo clean` empties it when nothing is building.

## When a task cannot be finished as written

If a task needs something only Anton can give, build everything up to that boundary, record the rest in `questions.md`, merge what is verified, and move on. If a task turns out to be wrong for the vision, fix the task and log the decision in `decisions.md`.

## Definition of done

- Every phase in `plan.md` is split into the queue and worked through, and the queue is empty.
- Every task is merged into `develop`, or is blocked only on something listed in `questions.md`.
- The full suite and every check in "How to run" pass on `develop`.
- README, `plan.md` and this file describe the code as it is.

Deployment is not part of the definition of done: Anton has deferred it, so "each phase ends deployed and in use" in `plan.md` applies once he takes it up again.

## Queue

Phase 10 of [plan.md](plan.md), dev-day and art stories, split into pull-request-sized tasks. Take them from the top. How graphics are made is in [decisions.md](decisions.md).

1. **Stories and what they are made from.** On the Videos page a member starts a story: a title, the brand, what was done and why in their own words, how long it should be (20 seconds to 4 minutes), and the registered videos it is made from, in order. The worker that has each video takes a small frame every few seconds, at most 300 of a video however long it is, and transcribes it if it has sound and no transcript. The story's page says how far that has come.
2. **What happens in the footage.** Claude, behind a trait of its own, reads each video's words and frames a window at a time against what the member wrote, and notes the moments that show the story: when, what is seen or said, and how telling it is. The page lists them with their frames, and a member can strike out ones that are not to be used.
3. **The edit plan.** From the notes and the member's words Claude proposes the story as parts in order: a stretch of footage with its speed (up to a time lapse of hours in seconds), a line said over it, or a graphic. The server checks that each stretch exists and that the whole is as long as asked. A member moves, changes and removes parts, and can have it proposed anew with a comment; parts they changed stay.
4. **Graphics.** The templates (a title, a number that changes, values compared, a curve over time, steps from cause to effect) are drawn as SVG from their data and how far their animation has come, by one crate the server and the worker share. The plan's page shows each as it will look, and a member corrects its words and numbers.
5. **The story rendered.** The worker renders the parts in order, from as many videos as there are on its computer, upright or wide, with the lines as captions and the footage's own sound where it plays at its own speed. The result is registered as a video of its own, so it can be watched, accepted, cut into shorts and narrated as any other, with the lines as the narration's first script.

When the queue is empty, splitting the next phase of `plan.md` into tasks here is the next task, and the run continues.

## Where the run stands

Phases 0, 1 and 2 are merged. Of phase 3, the knowledge record (search over contacts and their conversations) and inbound mail sync behind the `Mailbox` trait, with mail in the search, outbound mail sent only on approval, the Gmail mailbox client (fetch and send, tested against a fake Gmail API), connecting a Gmail account through Google's consent with its refresh token sealed, the server syncing every connected mailbox every five minutes (tested against a fake Google; the live run waits for Anton), Discord conversations pasted on a contact's page, and Twitch whispers (sent from a connected account on approval, and received through EventSub) are merged, which completes phase 3. Phase 4 is merged: the inbox of every draft awaiting a decision, the reminders of what needs attention, and the daily planning run in which the planning agent drafts replies and first messages for approval (live once Anton provides `ANTHROPIC_API_KEY`). Phase 5 is merged: a group's discovery criteria (Twitch categories found by name, languages, an average viewer range, a minimum of hours a week, YouTube search terms and an average views range), viewer sampling on Twitch every fifteen minutes (live once Anton provides the Twitch application), a daily scan of YouTube (live once Anton provides `YOUTUBE_API_KEY`), and a group's ranked suggestions from both, which become leads or are dismissed. Of phase 6, the Twitch streams of creators under contract are tracked and listed with their contract, they propose deliverables as delivered or missed in the inbox for a member to confirm, and their past broadcasts are linked from the streams and the evidence; a video deliverable is proposed as delivered by an upload to the creator's YouTube channel that names one of the group's search terms. The stretches of streams that confirm a deliverable are clipped from their past broadcasts and kept (clipping live once yt-dlp is set up, item 8 of `questions.md`). Phase 7 is merged: Google Ads accounts are connected from the Budget page, and the cost of the ad campaigns a member links to the plan is read into the ledger once a day, and changes of their daily budgets that a member or the daily planning run proposes are made once a member approves them (tested against a fake Google Ads API; the live run waits for item 9 of `questions.md`). Of phase 8, video workers are added on the Videos page and do the server's jobs, the first of which is to check the programs on their computer. They register the videos on their computer with a brand, and transcribe them. Moments that work as shorts are proposed from the transcript for a member to adjust and approve (live once Anton provides `ANTHROPIC_API_KEY`). Each shows a still, and an approved one is rendered as an upright short with subtitles, which a member watches and accepts. That completes phase 8. The last of phase 6 is merged too: a kept clip is checked against its contract's terms by a worker and then the language model, and a member confirms what was found into the evidence (live once Anton provides `ANTHROPIC_API_KEY`). Phase 9 is merged: a script is written for a part of a video, read aloud by a guide voice that times it, recorded in the browser with the words lit up in time, and laid over the part with subtitles as an upright or wide video (a real microphone and Safari are untried).
