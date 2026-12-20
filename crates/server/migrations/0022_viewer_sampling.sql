-- Twitch keeps no viewer history, so the server samples live streams itself.
-- The samples are public data about channels, shared by every organisation.

-- One sampling round: the live streams in every category some group's
-- discovery criteria name, then the channels found that way.
create table sampling_rounds (
    id bigint generated always as identity primary key,
    started_at timestamptz not null default now(),
    finished_at timestamptz
);

-- A channel found live in a criteria category, followed from then on by
-- channel, whatever it streams.
create table tracked_channels (
    channel_id text primary key,
    login text not null,
    display_name text not null,
    first_found_at timestamptz not null default now(),
    last_found_at timestamptz not null default now(),
    -- The rounds that looked for the channel, chosen without regard to
    -- whether it was live, and how many of them found it live. Their ratio
    -- gives its hours streamed a week.
    checked_rounds integer not null default 0,
    live_rounds integer not null default 0 check (live_rounds <= checked_rounds),
    -- When a round last looked for it; rounds that cannot look for every
    -- channel look for the longest unchecked first.
    last_checked_at timestamptz
);

-- A channel seen live in a round.
create table stream_samples (
    round_id bigint not null references sampling_rounds on delete cascade,
    channel_id text not null references tracked_channels on delete cascade,
    viewers integer not null check (viewers >= 0),
    language text not null,
    category_id text not null,
    category_name text not null,
    title text not null,
    primary key (channel_id, round_id)
);

create index stream_samples_category on stream_samples (category_id, channel_id);
