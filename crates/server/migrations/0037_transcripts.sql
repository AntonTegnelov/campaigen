-- What is said in a video, as far as it has been transcribed. A worker
-- sends it in stretches that follow on each other.
create table transcripts (
    source_id uuid primary key references video_sources on delete cascade,
    -- The language spoken, or 'auto' for the transcriber to tell.
    language text not null check (language ~ '^([a-z]{2,3}|auto)$'),
    done_ms bigint not null default 0 check (done_ms >= 0),
    finished_at timestamptz
);

create table transcript_lines (
    source_id uuid not null references transcripts on delete cascade,
    -- Lines are kept in the order they are said.
    from_ms bigint not null,
    position integer not null,
    to_ms bigint not null,
    text text not null,
    -- Each word with its own times.
    words jsonb not null,
    primary key (source_id, from_ms, position),
    check (0 <= from_ms and from_ms <= to_ms)
);

-- A job about a video goes with it.
alter table worker_jobs
    add column source_id uuid references video_sources on delete cascade;

create index worker_jobs_source on worker_jobs (source_id, created_at)
    where source_id is not null;
