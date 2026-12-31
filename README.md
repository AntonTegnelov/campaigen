# Campaigen

The marketing ERP for Parabel Game Studio: campaign planning, budgets, influencer contacts and contracts, agent-prepared work for human approval, and a local AI video editor for short-form video about the game.

- [docs/vision.md](docs/vision.md): what Campaigen is for.
- [docs/plan.md](docs/plan.md): architecture, phases and open decisions.
- [docs/run.md](docs/run.md): how an agent builds it continuously, and the queue of work.

## Layout

- `crates/server`: the Rust server (API, sign-in, the host for the web app). Migrations live in `crates/server/migrations`.
- `crates/worker`: the program that edits video on a team member's own computer. `crates/worker-api` holds what it and the server say to each other, and `crates/graphics` draws the graphics of stories for both.
- `web`: the SvelteKit web app, built to static files the server serves.
- `.sqlx`: the query cache that lets the server build without a database. Regenerate it after changing a query.

## Development

Toolchains are pinned in `mise.toml`; run commands through `mise exec --` or an activated mise shell. A local Postgres is needed, with its URL in a `.env` file at the repository root:

```sh
DATABASE_URL=postgres://campaigen:campaigen@localhost/campaigen
```

Server:

```sh
sqlx migrate run --source crates/server/migrations
cargo clippy --all-targets
cargo test                     # also regenerates web/src/lib/api/generated
cargo sqlx prepare --workspace -- --all-targets   # after changing a query
```

The integration tests are one program, `crates/server/tests/integration`, so the server is linked once for all of them. A new test file is added to that folder and listed in its `main.rs`. To run one file's tests: `cargo test --test integration contracts::`.

Web app:

```sh
cd web
pnpm install
pnpm lint && pnpm check && pnpm test
pnpm dev                       # proxies /api, /auth, /mail, /twitch, /discord and /ads to the server on :8080
```

Running the server needs a Google OAuth client (web application type) with `<PUBLIC_URL>/auth/callback` as an authorised redirect URI:

```sh
campaigen-server serve --public-url http://localhost:8080 \
  --google-client-id ... --google-client-secret ...
```

Connecting a Gmail account to an organisation also needs, on the same OAuth client, the Gmail API enabled, the scopes `gmail.readonly` and `gmail.send`, and `<PUBLIC_URL>/mail/callback` as a second redirect URI, and the server needs `GRANT_KEY`, 32 random bytes in base64 (`openssl rand -base64 32`) that refresh tokens are sealed with. Without it the server runs, and connecting Gmail is unavailable.

Videos are edited on a team member's own computer by `campaigen-worker`. It needs `ffmpeg` (built with libx264 and libass, as the usual packages are) with `ffprobe` and the command line program of `whisper.cpp` there (1.9.6 is tested; one without `--carry-initial-prompt` is too old); `FFMPEG`, `FFPROBE` and `WHISPER_CLI` name them when they are not on the path. `WHISPER_MODEL` names the file of a [speech model for whisper.cpp](https://huggingface.co/ggerganov/whisper.cpp), such as `ggml-large-v3-turbo.bin`; one whose name ends in `.en` hears only English. `WHISPER_VOICE_MODEL` names the file of the small [Silero model](https://huggingface.co/ggml-org/whisper-vad) that tells speech from silence. For narrations it can also read scripts aloud, with the program `sherpa-onnx-offline-tts` of [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx/releases) (2.0.4 is tested), which `SHERPA_TTS` names when it is not on the path, and the voice [Supertonic 3](https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2), whose folder `GUIDE_VOICE` names; everything else works without them. Add the worker on the Videos page, then run it with the settings the page shows:

```sh
CAMPAIGEN_SERVER=<PUBLIC_URL> CAMPAIGEN_WORKER_TOKEN=<token> cargo run --release -p campaigen-worker -- run
```

Connecting Google Ads accounts, whose spend Campaigen reads, needs on the same OAuth client the Google Ads API enabled, the scope `https://www.googleapis.com/auth/adwords`, and `<PUBLIC_URL>/ads/callback` as an authorised redirect URI. The client's Google Cloud project needs Explorer access to read accounts other than test accounts. It uses `GRANT_KEY` too.

Connecting a Twitch account, which whispers to contacts are sent from, needs a Twitch application (from the Twitch developer console) with `<PUBLIC_URL>/twitch/callback` as its OAuth redirect URL, given to the server as `TWITCH_CLIENT_ID` and `TWITCH_CLIENT_SECRET`, together with `GRANT_KEY`. The account itself needs a verified phone number to send whispers. Without these the server runs, and connecting Twitch is unavailable. The client id and secret alone are enough for discovery: searching Twitch's categories, and sampling the viewers of the streams in the categories groups look for every fifteen minutes.

Reading the Discord servers shared with contacts needs a Discord application (from the Discord Developer Portal) with `<PUBLIC_URL>/discord/callback` as a redirect, and its bot with Message Content Intent and Requires OAuth2 Code Grant turned on. The server takes them as `DISCORD_CLIENT_ID`, `DISCORD_CLIENT_SECRET` and `DISCORD_BOT_TOKEN`. A member then creates a Discord server for a company, invites them, and connects it on the contact's page. Without these the server runs, and Discord conversations can still be pasted in.

Discovery scans YouTube once a day for the search terms groups name, which needs `YOUTUBE_API_KEY`, an API key with the YouTube Data API v3 enabled in a Google Cloud project. Without it the server runs and YouTube is not scanned.

Claude drafts replies to contacts and first messages to leads in the daily planning run, finds moments for shorts in the videos, checks kept clips against contracts, and goes through the footage of stories and plans them. That needs `ANTHROPIC_API_KEY`, an API key from the Claude Console. Without it the server runs, the planning run makes its tasks, and the rest is unavailable.

## Logo

`web/src/lib/assets/logo.svg` is the reference version. Every other version is made from it by `pnpm logo` in `web`: the browser and phone icons of the web app, and the files in `brand` for use elsewhere (black, white and app icon, as SVG and PNG). Change only the reference, run the command and commit the result.

## Access

Only members of an organisation can sign in. Organisations and memberships are managed from the command line:

```sh
campaigen-server create-organisation "Parabel Game Studio"
campaigen-server add-member "Parabel Game Studio" someone@example.com
```
