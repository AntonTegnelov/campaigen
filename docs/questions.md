# Questions for Anton

What a run needs from Anton, each with the default the run takes meanwhile. The run never waits for an answer; each open item is also reported for the central list. Answer under an item (or tell voice Claude), and the next task applies it.

## Open

1. **Discord: studio bot or pasted conversations?** Default: conversations are pasted in by hand (see [decisions.md](decisions.md)).
2. **Does the studio have a Google Workspace domain?** Default: the Gmail adapter works either way; with a plain Google account, the mail connection has to be renewed every seven days while the OAuth app is in testing.
3. **Gmail on the Google OAuth client, and a mailbox to try it on.** In Google Cloud, the project of the sign-in OAuth client needs the Gmail API enabled and the scopes `gmail.readonly` and `gmail.send` on its consent screen. Needed for the first live run of the Gmail mailbox (the connecting task in [run.md](run.md)). Default: the mailbox is built and tested against a fake Gmail API, and its live run waits.
4. **A Twitch developer application.** Needed for the first live run of Twitch messaging and, later, discovery. Default: built against a fake and fixtures.
