-- A story: a short video edited from a day's footage and what the person
-- who did the work writes about it.
create table stories (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    title text not null check (btrim(title) <> ''),
    -- What was done and why.
    account text not null check (btrim(account) <> ''),
    length_ms bigint not null check (length_ms between 20000 and 240000),
    created_at timestamptz not null default now(),
    unique (organisation_id, id)
);

create index stories_organisation on stories (organisation_id, created_at);

-- The videos it is made from, in the order they were filmed.
create table story_videos (
    story_id uuid not null references stories on delete cascade,
    source_id uuid not null references video_sources on delete cascade,
    position integer not null check (position >= 0),
    primary key (story_id, source_id),
    unique (story_id, position)
);

create index story_videos_source on story_videos (source_id);

-- What a video looks like: a small frame every so often, taken by the
-- worker that has it.
create table source_looks (
    source_id uuid primary key references video_sources on delete cascade,
    every_ms bigint not null check (every_ms > 0),
    finished_at timestamptz
);

create table source_frames (
    source_id uuid not null references source_looks on delete cascade,
    at_ms bigint not null check (at_ms >= 0),
    jpeg bytea not null check (octet_length(jpeg) between 1 and 300000),
    primary key (source_id, at_ms)
);
