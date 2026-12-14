-- Lets a task name a phase or group together with its campaign, so the
-- database keeps them in the same campaign.
alter table phases add unique (campaign_id, id);
alter table campaign_groups add unique (campaign_id, id);

-- A task belongs to a brand or to a campaign, optionally within one of the
-- campaign's phases and groups. It is due on a date, on a campaign day
-- (which becomes a date once the campaign has one), or not at all.
create table tasks (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    brand_id uuid,
    campaign_id uuid,
    phase_id uuid,
    group_id uuid,
    title text not null check (btrim(title) <> ''),
    notes text not null default '',
    due_on date,
    due_day integer check (due_day between 1 and 65535),
    assignee_id uuid,
    done_at timestamptz,
    created_at timestamptz not null default now(),
    check (num_nonnulls(brand_id, campaign_id) = 1),
    check (num_nonnulls(due_on, due_day) <= 1),
    -- Phases, groups and campaign days only exist inside a campaign. The
    -- composite foreign keys below do not check rows whose campaign_id is
    -- null, so this does.
    check (campaign_id is not null or num_nonnulls(phase_id, group_id, due_day) = 0),
    unique (organisation_id, id),
    foreign key (organisation_id, brand_id)
        references brands (organisation_id, id) on delete cascade,
    foreign key (organisation_id, campaign_id)
        references campaigns (organisation_id, id) on delete cascade,
    foreign key (campaign_id, phase_id)
        references phases (campaign_id, id) on delete set null (phase_id),
    foreign key (campaign_id, group_id)
        references campaign_groups (campaign_id, id) on delete set null (group_id),
    -- A member who leaves the organisation stops being anyone's assignee.
    foreign key (organisation_id, assignee_id)
        references memberships (organisation_id, user_id) on delete set null (assignee_id)
);

create index tasks_organisation on tasks (organisation_id);
create index tasks_brand on tasks (brand_id) where brand_id is not null;
create index tasks_campaign on tasks (campaign_id) where campaign_id is not null;
create index tasks_phase on tasks (phase_id) where phase_id is not null;
create index tasks_group on tasks (group_id) where group_id is not null;
create index tasks_assignee on tasks (assignee_id) where assignee_id is not null;
