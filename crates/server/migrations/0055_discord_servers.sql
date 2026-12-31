-- A connection to Discord adds the bot to a server that belongs to one
-- contact, so it remembers the contact it was started from.
alter table pending_connections
    drop constraint pending_connections_service_check,
    add constraint pending_connections_service_check
        check (service in ('gmail', 'twitch', 'google_ads', 'discord')),
    add column party_id uuid,
    add constraint pending_connections_party
        check ((service = 'discord') = (party_id is not null)),
    add foreign key (organisation_id, party_id)
        references parties (organisation_id, id) on delete cascade;

-- A Discord server the organisation shares with one contact. Everything
-- written where the bot can read is part of the contact's conversation.
create table discord_servers (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    party_id uuid not null,
    -- Discord's id for the server. A server has one contact.
    guild_id text not null unique check (guild_id <> ''),
    name text not null,
    -- The bot is no longer in the server; a member has to add it again.
    removed boolean not null default false,
    -- When every channel of it was last read.
    read_at timestamptz,
    unique (organisation_id, id),
    foreign key (organisation_id, party_id)
        references parties (organisation_id, id) on delete cascade
);

create index discord_servers_party on discord_servers (organisation_id, party_id);

-- How far each channel or thread of a server has been read.
create table discord_channels (
    server_id uuid not null references discord_servers on delete cascade,
    channel_id text not null,
    -- Discord's id of the last message read.
    last_read text not null,
    primary key (server_id, channel_id)
);

create table discord_server_messages (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null,
    server_id uuid not null,
    -- Discord's id for the message, so one read twice is kept once.
    message_id text not null,
    author_id text not null,
    author_name text not null,
    body text not null check (btrim(body) <> ''),
    sent_at timestamptz not null,
    unique (server_id, message_id),
    foreign key (organisation_id, server_id)
        references discord_servers (organisation_id, id) on delete cascade
);

create index discord_server_messages_search on discord_server_messages
    using gin (to_tsvector('simple', body));

-- The Discord accounts of the organisation's own people. What they write
-- in a contact's server is sent to the contact; the rest is from it.
create table discord_own_accounts (
    organisation_id uuid not null references organisations on delete cascade,
    user_id text not null,
    primary key (organisation_id, user_id)
);

create or replace view conversations as
select m.organisation_id, m.party_id, m.id, m.channel, m.direction, m.sent_at, m.body,
       m.logged_by, null::text as subject, m.logged_at,
       null::text as author, null::text as server
from messages m
union all
select ml.organisation_id, taken.party_id, ml.id, 'email', ml.direction, ml.sent_at, ml.body,
       null, ml.subject, null, null, null
from (
    -- A contact with two addresses on one mail takes part in it once.
    select distinct i.party_id, ml.id as mail_id
    from party_identities i
    join mail ml on ml.organisation_id = i.organisation_id
                and ml.participants @> array[lower(i.handle)]
    where i.channel = 'email'
) taken
join mail ml on ml.id = taken.mail_id
union all
select w.organisation_id, i.party_id, w.id, 'twitch', 'inbound', w.sent_at, w.body,
       null, null, null, null, null
from party_identities i
join received_whispers w on w.organisation_id = i.organisation_id
                        and w.from_login = lower(i.handle)
where i.channel = 'twitch'
union all
select s.organisation_id, s.party_id, dm.id, 'discord',
       case when own.user_id is null then 'inbound' else 'outbound' end,
       dm.sent_at, dm.body, null, null, null, dm.author_name, s.name
from discord_servers s
join discord_server_messages dm on dm.server_id = s.id
left join discord_own_accounts own on own.organisation_id = s.organisation_id
                                  and own.user_id = dm.author_id;
