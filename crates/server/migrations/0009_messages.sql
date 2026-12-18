-- One row per message to or from a party, on any channel. Together they
-- are the record of the conversation with that party, and they go when
-- the party is deleted.
create table messages (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    party_id uuid not null,
    channel text not null check (channel in ('email', 'twitch', 'discord', 'youtube', 'other')),
    direction text not null check (direction in ('inbound', 'outbound')),
    sent_at timestamptz not null,
    body text not null check (btrim(body) <> ''),
    logged_at timestamptz not null default now(),
    logged_by uuid not null references users,
    foreign key (organisation_id, party_id)
        references parties (organisation_id, id) on delete cascade
);

create index messages_party on messages (party_id, sent_at desc);
