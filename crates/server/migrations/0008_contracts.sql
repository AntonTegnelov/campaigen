-- A contract records what a party has agreed to do for a campaign group,
-- and for what fee. Contracts are facts about a relationship, so a party
-- or a group with contracts cannot be deleted.
create table contracts (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    party_id uuid not null,
    group_id uuid not null,
    fee_minor bigint not null check (fee_minor between 0 and 1000000000000),
    currency text not null check (currency ~ '^[A-Z]{3}$'),
    terms text not null default '',
    -- Only a signed contract commits its fee.
    status text not null check (status in ('draft', 'signed', 'cancelled')),
    created_at timestamptz not null default now(),
    unique (organisation_id, id),
    foreign key (organisation_id, party_id) references parties (organisation_id, id),
    foreign key (organisation_id, group_id) references campaign_groups (organisation_id, id)
);

create index contracts_organisation on contracts (organisation_id);
create index contracts_party on contracts (party_id);
create index contracts_group on contracts (group_id);

-- What a contract obliges the party to do: what, optionally for how long
-- and by when. It is due on a date, on a day of the contract's campaign
-- (which becomes a date once the campaign has one), or not at all.
create table deliverables (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    contract_id uuid not null,
    description text not null check (btrim(description) <> ''),
    duration_minutes integer check (duration_minutes between 1 and 65535),
    due_on date,
    due_day integer check (due_day between 1 and 65535),
    status text not null check (status in ('pending', 'verified', 'missed')),
    -- What shows that it was delivered or missed, such as a link to a VOD.
    evidence text not null default '',
    created_at timestamptz not null default now(),
    check (num_nonnulls(due_on, due_day) <= 1),
    foreign key (organisation_id, contract_id)
        references contracts (organisation_id, id) on delete cascade
);

create index deliverables_contract on deliverables (contract_id);
