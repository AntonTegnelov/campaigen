-- What a group looks for on YouTube: search terms, since YouTube files no
-- video under a game, and a range of average views per video.
alter table discovery_criteria
    add column youtube_terms text[] not null default '{}',
    add column min_average_views integer check (min_average_views >= 0),
    add column max_average_views integer check (max_average_views >= 0),
    add check (min_average_views <= max_average_views);

-- A daily scan: a search of each term, then a refresh of the channels found.
create table youtube_scans (
    id bigint generated always as identity primary key,
    started_at timestamptz not null default now(),
    finished_at timestamptz
);

-- A channel some term found. Its details are refreshed while it keeps
-- being found.
create table youtube_channels (
    channel_id text primary key,
    title text not null,
    -- The channel's @handle; null until refreshed, or when it has none.
    handle text,
    -- Null until refreshed, or when the channel hides the count.
    subscribers bigint check (subscribers >= 0),
    uploads_playlist text,
    first_found_at timestamptz not null default now(),
    last_found_at timestamptz not null default now(),
    refreshed_at timestamptz
);

-- Which terms found a channel, and when last. Terms are kept lower-case.
create table youtube_finds (
    channel_id text not null references youtube_channels on delete cascade,
    term text not null,
    last_found_at timestamptz not null default now(),
    primary key (channel_id, term)
);

create index youtube_finds_term on youtube_finds (term);

-- A channel's latest uploads as of its last refresh.
create table youtube_videos (
    video_id text primary key,
    channel_id text not null references youtube_channels on delete cascade,
    title text not null,
    published_at timestamptz not null,
    views bigint not null check (views >= 0),
    -- The spoken language, when the channel states it.
    language text,
    refreshed_at timestamptz not null default now()
);

create index youtube_videos_channel on youtube_videos (channel_id, published_at desc);
