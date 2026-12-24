-- What a person will say over a part of a video: the script, one line per
-- thought, and the part it is spoken over.
create table narrations (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    source_id uuid not null,
    title text not null check (btrim(title) <> ''),
    from_ms bigint not null check (from_ms >= 0),
    to_ms bigint not null check (to_ms > from_ms),
    script text not null check (btrim(script) <> ''),
    created_at timestamptz not null default now(),
    unique (organisation_id, id),
    foreign key (organisation_id, source_id)
        references video_sources (organisation_id, id) on delete cascade
);

create index narrations_source on narrations (source_id, created_at);
