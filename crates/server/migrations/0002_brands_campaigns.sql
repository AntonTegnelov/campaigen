create table brands (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    name text not null check (btrim(name) <> ''),
    unique (organisation_id, name),
    unique (organisation_id, id)
);

-- A campaign carries its organisation so every query can scope by it, and
-- the composite key to brands keeps it inside its brand's organisation.
-- Deleting a brand that still has campaigns is refused.
create table campaigns (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    brand_id uuid not null,
    name text not null check (btrim(name) <> ''),
    goal text not null default '',
    starts_on date,
    duration_days integer check (duration_days between 1 and 65535),
    unique (organisation_id, id),
    foreign key (organisation_id, brand_id) references brands (organisation_id, id)
);

create index campaigns_brand on campaigns (organisation_id, brand_id);
