-- Parties are the people and companies an organisation deals with:
-- creators, agencies, platforms. A party belongs to the organisation, not
-- to a campaign, because the relationship outlasts any one campaign.
create table parties (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    kind text not null check (kind in ('person', 'company')),
    name text not null check (btrim(name) <> ''),
    notes text not null default '',
    -- Where the party stands on the way from first contact to delivery.
    -- Null for parties that are not followed that way, such as an ad
    -- platform.
    pipeline_stage text check (pipeline_stage in
        ('lead', 'contacted', 'negotiating', 'signed', 'delivered', 'declined')),
    unique (organisation_id, id)
);

create index parties_organisation on parties (organisation_id);

-- Where a party can be reached: an address or a handle on a channel.
create table party_identities (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    party_id uuid not null,
    channel text not null check (channel in ('email', 'twitch', 'discord', 'youtube', 'other')),
    handle text not null check (btrim(handle) <> ''),
    foreign key (organisation_id, party_id)
        references parties (organisation_id, id) on delete cascade
);

-- An address or handle leads to one party, so a message from it can be
-- filed without asking. The channel "other" stands for many services, where
-- two parties may well share a handle.
create unique index party_identities_one_party
    on party_identities (organisation_id, channel, lower(handle))
    where channel <> 'other';
create index party_identities_party on party_identities (party_id);
