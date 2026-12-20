-- A whisper one of the organisation's Twitch accounts received. Like mail,
-- it is not filed under a party when it arrives: a contact's conversation
-- includes the whispers from any of its Twitch logins.
create table received_whispers (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    twitch_account_id uuid not null,
    -- Twitch's id for the whisper, so one delivered twice is kept once.
    whisper_id text not null,
    from_user_id text not null,
    -- The sender's login, lower-cased.
    from_login text not null,
    body text not null,
    sent_at timestamptz not null,
    unique (twitch_account_id, whisper_id),
    foreign key (organisation_id, twitch_account_id)
        references twitch_accounts (organisation_id, id) on delete cascade
);

create index received_whispers_sender on received_whispers (organisation_id, from_login);
