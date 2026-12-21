-- The YouTube channels a group's members have said do not fit it: its
-- suggestions leave them out.
create table youtube_dismissals (
    group_id uuid not null,
    organisation_id uuid not null,
    channel_id text not null references youtube_channels on delete cascade,
    dismissed_at timestamptz not null default now(),
    primary key (group_id, channel_id),
    foreign key (organisation_id, group_id)
        references campaign_groups (organisation_id, id) on delete cascade
);
