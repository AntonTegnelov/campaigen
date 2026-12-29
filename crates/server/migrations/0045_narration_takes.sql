-- The part a narration is spoken over as a small silent video, to record
-- against in a browser. The worker that has the video makes it. Its file is
-- in the object store once it has a size; one that belongs to no narration
-- any more is deleted with its file.
create table narration_previews (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    narration_id uuid,
    size_bytes bigint check (size_bytes > 0),
    created_at timestamptz not null default now(),
    foreign key (organisation_id, narration_id)
        references narrations (organisation_id, id) on delete set null (narration_id)
);

create unique index narration_previews_narration on narration_previews (narration_id);

create index worker_jobs_preview on worker_jobs ((work->>'preview_id'))
    where work->>'kind' = 'preview';

-- A person saying a narration, as their browser recorded it. Its file is in
-- the object store; one that is being saved or was deleted belongs to no
-- narration, and is deleted with its file.
create table narration_takes (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    narration_id uuid,
    -- What was recorded before the part of the video started.
    offset_ms integer not null check (offset_ms between 0 and 10000),
    format text not null check (format in ('mp4', 'webm')),
    size_bytes bigint not null check (size_bytes > 0),
    -- The lines that were to be said.
    script text not null,
    recorded_by uuid references users,
    recorded_at timestamptz not null default now(),
    foreign key (organisation_id, narration_id)
        references narrations (organisation_id, id) on delete set null (narration_id)
);

create index narration_takes_narration on narration_takes (narration_id, recorded_at);

-- The take that is used.
alter table narrations
    add column take_id uuid references narration_takes on delete set null;
