-- What a campaign group looks for when creators are discovered for it,
-- beside the group's free-text criteria. One row per group that has any.
create table discovery_criteria (
    group_id uuid primary key,
    organisation_id uuid not null references organisations on delete cascade,
    -- Twitch's language codes, such as "en" or "sv"; empty for any.
    languages text[] not null default '{}',
    min_average_viewers integer check (min_average_viewers >= 0),
    max_average_viewers integer check (max_average_viewers >= 0),
    min_hours_per_week integer check (min_hours_per_week between 0 and 168),
    check (min_average_viewers <= max_average_viewers),
    foreign key (organisation_id, group_id)
        references campaign_groups (organisation_id, id) on delete cascade
);

-- The Twitch categories (games) a group's creators stream.
create table discovery_categories (
    group_id uuid not null references discovery_criteria on delete cascade,
    category_id text not null,
    name text not null,
    primary key (group_id, category_id)
);
