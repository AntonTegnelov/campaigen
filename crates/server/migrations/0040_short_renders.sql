-- A cut rendered as an upright video with subtitles by the worker that has
-- its source. A cut has one at most: a new one takes the place of the old,
-- which then belongs to no cut and is deleted with its file.
create table short_renders (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    cut_id uuid unique,
    -- Where the part of the picture that is kept lies, in thousandths of the
    -- way from the left or the top; null when the whole picture is shown.
    crop_at integer check (crop_at between 0 and 1000),
    -- Its file in the object store, once the worker uploaded it.
    object_key text,
    size_bytes bigint,
    accepted_by uuid references users,
    accepted_at timestamptz,
    created_at timestamptz not null default now(),
    check ((object_key is null) = (size_bytes is null)),
    check ((accepted_by is null) = (accepted_at is null)),
    check (accepted_at is null or object_key is not null),
    foreign key (organisation_id, cut_id)
        references video_cuts (organisation_id, id) on delete set null (cut_id)
);

-- The job of a render, which names it.
create index worker_jobs_render on worker_jobs ((work->>'render_id'))
    where work->>'kind' = 'render';
