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
   `cargo test --locked --config 'target.x86_64-unknown-linux-gnu.runner=["env","DATABASE_URL=<its URL>"]'`. One file's tests: `cargo test --test integration clips::`.

   A change to the web app is also looked at in a headless browser, not only type-checked.
3. **Review:** run `claude-review <number>` once, decide each finding once (fix, issue, or decline), reply to each.
4. **Merge** into `develop` with a merge commit, close or comment on the issues, delete the branch.
6. **Next task at once.** No pause between tasks.

## Where the agent runs

The usual place is the `campaigen` container: Debian, toolchains from `mise.toml`, a local Postgres with the role `campaigen`, Debian's `ffmpeg` package, which the worker's tests need, a per-repo GitHub token, outbound internet only. It has no credentials for Google, Twitch, Discord or any other third-party service, and none are to be fetched. So:

- Everything that talks to a third party sits behind a trait with an in-memory fake (see [plan.md](plan.md)). The domain, the API and the web app are verified end to end against the fakes.
- An adapter for a real service is tested against saved, sanitised fixtures of the service's documented responses. Its first live run waits for Anton's credentials and is listed in `questions.md`.

## GitHub and CI

GitHub Actions runs `.github/workflows/ci.yml` on every pull request and on `develop`: every check in "How to run" except the headless browser look, on our own runner (`[self-hosted, home]`). The jobs have no root there, so a system package they need is installed on that machine by whoever runs it, never by the workflow. A pull request is merged only when `gh pr checks <number>` passes on its last commit; read a failure with `gh run view --log-failed`. Nothing checks the worker on Windows automatically: `.github/workflows/worker.yml` does it on GitHub's own machines, started by hand (possible once the file is on `main`), and goes back to running on worker pull requests once billing there works. If GitHub itself is unreachable, keep committing locally, retry later in the run, and do not stop.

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

Phase 9 of [plan.md](plan.md), video narration, split into pull-request-sized tasks. Take them from the top.

1. **Narration scripts.** On a registered video's page a member adds a narration: a title, the part of the video it is spoken over (up to four minutes), and the script, one line per thought. The page says at once how long the words take at an ordinary pace against the length of the part. A narration can be changed and deleted.
2. **The guide voice.** A worker reads the script aloud behind a `Speaker` trait, whose implementation runs `sherpa-onnx-offline-tts` with a voice on that computer, line by line, and has `whisper.cpp` tell when each word of the script is said. The sound and the times are uploaded. The page plays the voice, marks the word being said, and says whether the script fits the part and which lines are longest. Changing the script makes the voice out of date. The program and the voice are optional in the worker's tool check: a computer without them does all other work.
3. **Recording against the guide.** The worker renders the part as a small silent video for the browser. The page plays it with the script over it, each word lit up at the time the guide voice says it and the guide itself silent, and records the member's microphone. A member keeps several takes, listens to each over the picture and chooses one.
4. **The narrated video.** The worker lays the chosen take over the part, evens out its loudness, keeps the original sound low beneath it or leaves it out, adds subtitles timed by the take and written as the script has them, and frames it upright as shorts are or leaves it wide. A member watches it, and accepts it or has it made again with other choices.

When the queue is empty, splitting the next phase of `plan.md` into tasks here is the next task, and the run continues.

## Where the run stands

Phases 0, 1 and 2 are merged. Of phase 3, the knowledge record (search over contacts and their conversations) and inbound mail sync behind the `Mailbox` trait, with mail in the search, outbound mail sent only on approval, the Gmail mailbox client (fetch and send, tested against a fake Gmail API), connecting a Gmail account through Google's consent with its refresh token sealed, the server syncing every connected mailbox every five minutes (tested against a fake Google; the live run waits for Anton), Discord conversations pasted on a contact's page, and Twitch whispers (sent from a connected account on approval, and received through EventSub) are merged, which completes phase 3. Phase 4 is merged: the inbox of every draft awaiting a decision, the reminders of what needs attention, and the daily planning run in which the planning agent drafts replies and first messages for approval (live once Anton provides `ANTHROPIC_API_KEY`). Phase 5 is merged: a group's discovery criteria (Twitch categories found by name, languages, an average viewer range, a minimum of hours a week, YouTube search terms and an average views range), viewer sampling on Twitch every fifteen minutes (live once Anton provides the Twitch application), a daily scan of YouTube (live once Anton provides `YOUTUBE_API_KEY`), and a group's ranked suggestions from both, which become leads or are dismissed. Of phase 6, the Twitch streams of creators under contract are tracked and listed with their contract, they propose deliverables as delivered or missed in the inbox for a member to confirm, and their past broadcasts are linked from the streams and the evidence; a video deliverable is proposed as delivered by an upload to the creator's YouTube channel that names one of the group's search terms. The stretches of streams that confirm a deliverable are clipped from their past broadcasts and kept (clipping live once yt-dlp is set up, item 8 of `questions.md`). Phase 7 is merged: Google Ads accounts are connected from the Budget page, and the cost of the ad campaigns a member links to the plan is read into the ledger once a day, and changes of their daily budgets that a member or the daily planning run proposes are made once a member approves them (tested against a fake Google Ads API; the live run waits for item 9 of `questions.md`). Of phase 8, video workers are added on the Videos page and do the server's jobs, the first of which is to check the programs on their computer. They register the videos on their computer with a brand, and transcribe them. Moments that work as shorts are proposed from the transcript for a member to adjust and approve (live once Anton provides `ANTHROPIC_API_KEY`). Each shows a still, and an approved one is rendered as an upright short with subtitles, which a member watches and accepts. That completes phase 8. The last of phase 6 is merged too: a kept clip is checked against its contract's terms by a worker and then the language model, and a member confirms what was found into the evidence (live once Anton provides `ANTHROPIC_API_KEY`).
