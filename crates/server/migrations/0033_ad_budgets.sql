-- What the platform said an ad campaign may spend when its account was last
-- read: an amount a day of its own; a budget it shares with other ad
-- campaigns, or an amount for its whole run, neither of which Campaigen
-- changes. Null until the account is read.
alter table ad_campaigns
    add column budget_kind text check (budget_kind in ('daily', 'shared', 'total')),
    add column daily_budget_minor bigint check (daily_budget_minor >= 0),
    add check ((budget_kind is not distinct from 'daily') = (daily_budget_minor is not null));

-- A change of an ad campaign's daily budget that waits for a member's
-- approval. Approving moves it to "applying" before the platform is called,
-- as sending a mail draft does. A change the platform refused is "failed",
-- and one it did not confirm is "unconfirmed", until it is approved again
-- or deleted.
create table ad_budget_changes (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    ad_campaign_id uuid not null,
    -- The budget the change was proposed from; approving it is refused when
    -- the platform says another one.
    from_minor bigint not null check (from_minor >= 0),
    to_minor bigint not null check (to_minor between 1 and 1000000000000),
    reason text not null default '',
    status text not null default 'awaiting_approval'
        check (status in ('awaiting_approval', 'applying', 'applied', 'failed', 'unconfirmed')),
    failure text,
    created_by uuid not null references users,
    created_at timestamptz not null default now(),
    approved_by uuid references users,
    applied_at timestamptz,
    check (from_minor <> to_minor),
    check ((status = 'applied') = (applied_at is not null)),
    foreign key (organisation_id, ad_campaign_id)
        references ad_campaigns (organisation_id, id) on delete cascade
);

-- One change at a time, so none is proposed from a budget another is about
-- to change.
create unique index ad_budget_changes_one_open
    on ad_budget_changes (ad_campaign_id) where status <> 'applied';
