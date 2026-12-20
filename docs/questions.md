# Questions for Anton

What a run needs from Anton, each with the default the run takes meanwhile. The run never waits for an answer; each open item is also reported for the central list. Answer under an item (or tell voice Claude), and the next task applies it.

## Open

1. **Discord: studio bot or pasted conversations?** Default: conversations are pasted in by hand (see [decisions.md](decisions.md)).
2. **Does the studio have a Google Workspace domain?** Default: the Gmail adapter works either way; with a plain Google account, the mail connection has to be renewed every seven days while the OAuth app is in testing.
3. **Gmail on the Google OAuth client, and a mailbox to try it on.** In Google Cloud, the project of the sign-in OAuth client needs the Gmail API enabled, the scopes `gmail.readonly` and `gmail.send` on its consent screen, and `<PUBLIC_URL>/mail/callback` as an authorised redirect URI. The server then needs `GRANT_KEY` (32 random bytes in base64, kept in the project's vault). Needed for the first live run of connecting Gmail. Default: connecting and the mailbox are built and tested against a fake Google and Gmail, and the live run waits.
4. **A Twitch developer application, and the studio's Twitch account.** A confidential application in the Twitch developer console with `<PUBLIC_URL>/twitch/callback` as its OAuth redirect URL; its client id and secret go in the project's vault as `TWITCH_CLIENT_ID` and `TWITCH_CLIENT_SECRET`. The account whispers are sent from needs a verified phone number. Needed for the first live run of Twitch whispers and, later, discovery. Default: connecting and sending are built and tested against a fake Twitch, and the live run waits.
5. **An Anthropic API key for the planning agent.** A key from the Claude Console, in the project's vault as `ANTHROPIC_API_KEY`, ideally with a monthly spending limit set on the account. Needed for the first live run of the daily planning run. Default: the agent is built and tested against a fake, and the server runs without it.
