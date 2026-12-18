-- Phases are the time axis inside a campaign: listed in a chosen order,
-- each optionally placed by its first campaign day and its length, so they
-- exist before the campaign has a date and may overlap.
create table phases (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    campaign_id uuid not null,
    name text not null check (btrim(name) <> ''),
    position integer not null,
    start_day integer check (start_day between 1 and 65535),
    length_days integer check (length_days between 1 and 65535),
    unique (organisation_id, id),
    -- Deferred so a reorder can move positions past each other within one
    -- transaction.
    unique (campaign_id, position) deferrable initially deferred,
    foreign key (organisation_id, campaign_id)
        references campaigns (organisation_id, id) on delete cascade
);

-- Groups are the "who" axis inside a campaign: a set of creators or
-- channels with its own criteria.
create table campaign_groups (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    campaign_id uuid not null,
    name text not null check (btrim(name) <> ''),
    criteria text not null default '',
    unique (organisation_id, id),
    unique (campaign_id, name),
    foreign key (organisation_id, campaign_id)
        references campaigns (organisation_id, id) on delete cascade
);
