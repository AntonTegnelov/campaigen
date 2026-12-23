-- The search for the moments of a video that work as shorts. It goes
-- through the transcript in windows, and goes on after the last one.
create table cut_searches (
    source_id uuid primary key references video_sources on delete cascade,
    done_ms bigint not null default 0 check (done_ms >= 0),
    -- How much the language model declined to read.
    skipped_ms bigint not null default 0 check (skipped_ms >= 0),
    status text not null default 'waiting' check (status in ('waiting', 'finished', 'stopped')),
    failure text,
    asked_at timestamptz not null default now(),
    check ((status = 'stopped') = (failure is not null))
);

-- A part of a video proposed as a short. One that was declined stays, so it
-- is not proposed again.
create table video_cuts (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    source_id uuid not null,
    from_ms bigint not null check (from_ms >= 0),
    to_ms bigint not null,
    title text not null check (btrim(title) <> ''),
    -- Why it works by itself.
    why text not null,
    status text not null default 'proposed'
        check (status in ('proposed', 'approved', 'declined')),
    decided_by uuid references users,
    decided_at timestamptz,
    created_at timestamptz not null default now(),
    check (from_ms < to_ms),
    check ((status = 'proposed') = (decided_at is null)),
    unique (organisation_id, id),
    foreign key (organisation_id, source_id)
        references video_sources (organisation_id, id) on delete cascade
);

create index video_cuts_source on video_cuts (source_id, from_ms);
