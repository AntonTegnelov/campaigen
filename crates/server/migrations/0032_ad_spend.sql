-- An ad platform is the counterparty of what is spent on it: a party kept
-- off the pipeline, one per organisation.
alter table ad_accounts
    add column party_id uuid,
    -- When the account is next read: daily, and at once when it is connected
    -- or one of its campaigns is linked.
    add column read_due_at timestamptz not null default now(),
    add foreign key (organisation_id, party_id) references parties (organisation_id, id);

with made as (
    insert into parties (organisation_id, kind, name)
    select distinct organisation_id, 'company', 'Google Ads' from ad_accounts
    returning id, organisation_id
)
update ad_accounts a set party_id = made.id
from made where made.organisation_id = a.organisation_id;

alter table ad_accounts alter column party_id set not null;

-- A campaign on an ad platform. One linked to a brand, campaign or group of
-- the plan has its cost charged there, from the day the member chose.
create table ad_campaigns (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    ad_account_id uuid not null,
    -- The platform's stable id for the campaign; the name can change.
    external_id text not null check (external_id <> ''),
    name text not null,
    brand_id uuid,
    campaign_id uuid,
    group_id uuid,
    charged_from date,
    -- The last day whose cost is in the ledger; none since the last change
    -- of the link.
    read_through date,
    check (num_nonnulls(brand_id, campaign_id, group_id) <= 1),
    check (num_nonnulls(brand_id, campaign_id, group_id) = 0 or charged_from is not null),
    unique (organisation_id, id),
    unique (ad_account_id, external_id),
    foreign key (organisation_id, ad_account_id)
        references ad_accounts (organisation_id, id) on delete cascade,
    foreign key (organisation_id, brand_id)
        references brands (organisation_id, id) on delete set null (brand_id),
    foreign key (organisation_id, campaign_id)
        references campaigns (organisation_id, id) on delete set null (campaign_id),
    foreign key (organisation_id, group_id)
        references campaign_groups (organisation_id, id) on delete set null (group_id)
);

create index ad_campaigns_brand on ad_campaigns (brand_id) where brand_id is not null;
create index ad_campaigns_campaign on ad_campaigns (campaign_id) where campaign_id is not null;
create index ad_campaigns_group on ad_campaigns (group_id) where group_id is not null;

-- An entry is recorded by a member, or read from an ad campaign's cost on
-- the day it occurred. A day has one original entry; what the platform
-- revises later corrects the newest entry of the day.
alter table ledger_entries
    alter column recorded_by drop not null,
    add column ad_campaign_id uuid,
    add foreign key (organisation_id, ad_campaign_id)
        references ad_campaigns (organisation_id, id),
    add constraint ledger_entries_one_source check (num_nonnulls(recorded_by, ad_campaign_id) = 1);

create unique index ledger_entries_one_per_ad_day
    on ledger_entries (ad_campaign_id, occurred_on)
    where ad_campaign_id is not null and corrects_entry_id is null;
