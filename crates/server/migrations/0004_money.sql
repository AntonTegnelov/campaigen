-- Budget lines plan money for a brand (always-on spend), a campaign or a
-- group. They are plans, so they go when what they plan for is deleted.
create table budget_lines (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    brand_id uuid,
    campaign_id uuid,
    group_id uuid,
    name text not null check (btrim(name) <> ''),
    amount_minor bigint not null check (amount_minor between 0 and 1000000000000),
    currency text not null check (currency ~ '^[A-Z]{3}$'),
    check (num_nonnulls(brand_id, campaign_id, group_id) = 1),
    unique (organisation_id, id),
    foreign key (organisation_id, brand_id)
        references brands (organisation_id, id) on delete cascade,
    foreign key (organisation_id, campaign_id)
        references campaigns (organisation_id, id) on delete cascade,
    foreign key (organisation_id, group_id)
        references campaign_groups (organisation_id, id) on delete cascade
);

-- The ledger records money actually spent (positive) or returned
-- (negative). It is append-only: a mistake is corrected by a new entry
-- that points at the one it corrects. Because spend is a fact, a brand,
-- campaign or group with entries cannot be deleted.
create table ledger_entries (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations,
    brand_id uuid,
    campaign_id uuid,
    group_id uuid,
    occurred_on date not null,
    amount_minor bigint not null
        check (amount_minor <> 0 and amount_minor between -1000000000000 and 1000000000000),
    currency text not null check (currency ~ '^[A-Z]{3}$'),
    counterparty text not null check (btrim(counterparty) <> ''),
    category text not null check (category in
        ('creator_fees', 'advertising', 'production', 'tools_and_services', 'events', 'other')),
    description text not null default '',
    corrects_entry_id uuid,
    recorded_at timestamptz not null default now(),
    recorded_by uuid not null references users,
    check (num_nonnulls(brand_id, campaign_id, group_id) = 1),
    unique (organisation_id, id),
    foreign key (organisation_id, brand_id) references brands (organisation_id, id),
    foreign key (organisation_id, campaign_id) references campaigns (organisation_id, id),
    foreign key (organisation_id, group_id) references campaign_groups (organisation_id, id),
    foreign key (organisation_id, corrects_entry_id)
        references ledger_entries (organisation_id, id)
);

-- An entry is corrected at most once, so a cancelled amount cannot be
-- taken off twice.
create unique index ledger_entries_one_correction
    on ledger_entries (corrects_entry_id) where corrects_entry_id is not null;

-- The foreign key checks when a brand, campaign or group is deleted.
create index budget_lines_brand on budget_lines (brand_id) where brand_id is not null;
create index budget_lines_campaign on budget_lines (campaign_id) where campaign_id is not null;
create index budget_lines_group on budget_lines (group_id) where group_id is not null;
create index ledger_entries_brand on ledger_entries (brand_id) where brand_id is not null;
create index ledger_entries_campaign on ledger_entries (campaign_id) where campaign_id is not null;
create index ledger_entries_group on ledger_entries (group_id) where group_id is not null;

create function refuse_ledger_change() returns trigger language plpgsql as $$
begin
    raise exception 'ledger entries are append-only';
end;
$$;

create trigger ledger_entries_append_only
    before update or delete on ledger_entries
    for each row execute function refuse_ledger_change();
