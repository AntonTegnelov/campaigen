# Decisions

Choices taken during runs (see [run.md](run.md)), newest first. Each says what was chosen and why, so a later run does not reopen it without new evidence.

## Discord: conversations are pasted in by hand

Discord gives a bot only the servers it is in and the messages sent to the bot itself; reading a person's own DMs needs a self-bot, which breaks Discord's terms and risks the account ([plan.md](plan.md), "Integration realities"). Creators talk to people, not to a studio bot, so a bot would see little of the real conversation. Campaigen therefore files a Discord conversation that a member pastes on the contact's page. A studio bot can be added beside it later without changing how messages are stored. Open decision 1 of `plan.md` is answered with this default; Anton can overrule it in [questions.md](questions.md).

## Gmail: built against the API as for an external app in testing

Whether the studio has a Google Workspace domain is not known (open decision 2 of `plan.md`). The Gmail adapter is written so it works either way: it stores the refresh token and reconnects when Google revokes it, which an app in "testing" status needs every seven days and a Workspace internal app does not. Nothing in the code depends on the answer.

## Deployment waits for Anton

Anton deferred deployment himself. The phases are built and merged into `develop` without the "deployed and in use" step of `plan.md`, which applies again once he takes it up.
