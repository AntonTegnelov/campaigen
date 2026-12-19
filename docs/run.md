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

The rest of phase 3 of [plan.md](plan.md), channels, split into pull-request-sized tasks. Take them from the top.

1. **Connecting a Gmail mailbox.** A member connects the organisation's Gmail account through Google's consent screen for the Gmail read and send scopes, with the same OAuth client as sign-in. The refresh token is stored encrypted with a key from the server's environment, access tokens are refreshed from it, and a revoked connection shows as needing to be connected again. A `GmailProvider` implements `MailProvider` with `channels::gmail::GmailMailbox` and replaces `NoMailProvider` in `main.rs` when the key is configured. The live run waits for Anton.
2. **Background mail sync.** A job in the server syncs each connected mailbox every few minutes, logging failures with the mailbox and leaving the cursor where the last kept page put it.
3. **Discord conversations.** Paste a Discord conversation on a contact's page and file it as messages (see the Discord decision in `decisions.md`).
4. **Twitch messages.** Whatever Twitch's API allows for messaging creators, behind a trait, with the same approval rule for sending.

When the queue is empty, splitting the next phase of `plan.md` into tasks here is the next task, and the run continues.

## Where the run stands

Phases 0, 1 and 2 are merged. Of phase 3, the knowledge record (search over contacts and their conversations) and inbound mail sync behind the `Mailbox` trait, with mail in the search, outbound mail sent only on approval, and the Gmail mailbox client (fetch and send, tested against a fake Gmail API) are merged; the remaining channel tasks follow.
