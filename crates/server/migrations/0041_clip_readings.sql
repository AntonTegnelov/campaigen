-- What a worker found in a kept clip: what is said, and a still frame every
-- few seconds. It is gone through in stretches that follow on each other,
-- and goes with the clip.
create table clip_readings (
    clip_id uuid primary key references evidence_clips on delete cascade,
    -- The language spoken, or 'auto' until some of it was heard.
    language text not null default 'auto' check (language ~ '^([a-z]{2,3}|auto)$'),
    done_ms bigint not null default 0 check (done_ms >= 0),
    finished_at timestamptz
);

create table clip_lines (
    clip_id uuid not null references clip_readings on delete cascade,
    from_ms bigint not null,
    position integer not null,
    to_ms bigint not null,
    text text not null,
    primary key (clip_id, from_ms, position),
    check (0 <= from_ms and from_ms <= to_ms)
);

create table clip_frames (
    clip_id uuid not null references clip_readings on delete cascade,
    at_ms bigint not null check (at_ms >= 0),
    jpeg bytea not null check (octet_length(jpeg) between 1 and 300000),
    primary key (clip_id, at_ms)
);

-- A job about a clip goes with it.
alter table worker_jobs
    add column clip_id uuid references evidence_clips on delete cascade;

create index worker_jobs_clip on worker_jobs (clip_id, created_at)
    where clip_id is not null;

-- The workers whose last check of their programs found them all, and those
-- not checked yet. Only they are given work any worker can do.
create view equipped_workers as
select w.id, w.organisation_id
from workers w
left join lateral (select outcome from worker_jobs
                   where for_worker_id = w.id and work->>'kind' = 'check_tools'
                     and status = 'done'
                   order by ended_at desc limit 1) found on true
where not exists (select 1 from jsonb_array_elements(found.outcome->'tools') tool
                  where tool->>'version' is null);
