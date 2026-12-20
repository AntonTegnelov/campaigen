-- A whisper written to a contact that waits for a member's approval before
-- it is sent from one of the organisation's Twitch accounts. Its statuses
-- move as a mail draft's do: approving claims it as "sending" in one
-- conditional update, so one approval sends it once.
create table whisper_drafts (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    party_id uuid not null,
    twitch_account_id uuid not null,
    -- The contact's Twitch login, lower-cased.
    recipient text not null,
    body text not null check (btrim(body) <> '' and char_length(body) <= 500),
    status text not null default 'awaiting_approval'
        check (status in ('awaiting_approval', 'sending', 'sent', 'failed', 'unconfirmed')),
    failure text,
    created_by uuid not null references users,
    created_at timestamptz not null default now(),
    approved_by uuid references users,
    -- The message it became in the conversation, once sent.
    message_id uuid references messages on delete set null,
    foreign key (organisation_id, party_id)
        references parties (organisation_id, id) on delete cascade,
    foreign key (organisation_id, twitch_account_id)
        references twitch_accounts (organisation_id, id) on delete cascade
);

create index whisper_drafts_party on whisper_drafts (party_id, created_at);
