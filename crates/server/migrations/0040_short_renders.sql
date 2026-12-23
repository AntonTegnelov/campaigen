-- A cut rendered as an upright video with subtitles by the worker that has
-- its source. Its file is in the object store once it has a size. A cut has
-- one finished render and one that is not, at most: when another is
-- finished it takes the place of the first, which then belongs to no cut
-- and is deleted with its file.
create table short_renders (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    cut_id uuid,
    -- Where the part of the picture that is kept lies, in thousandths of the
    -- way from the left or the top; null when the whole picture is shown.
    crop_at integer check (crop_at between 0 and 1000),
    size_bytes bigint check (size_bytes > 0),
    accepted_by uuid references users,
    accepted_at timestamptz,
    created_at timestamptz not null default now(),
    check ((accepted_by is null) = (accepted_at is null)),
    check (accepted_at is null or size_bytes is not null),
    foreign key (organisation_id, cut_id)
        references video_cuts (organisation_id, id) on delete set null (cut_id)
);

create unique index short_renders_finished on short_renders (cut_id)
    where size_bytes is not null;
create unique index short_renders_unfinished on short_renders (cut_id)
    where size_bytes is null;

-- The job of a render, which names it.
create index worker_jobs_render on worker_jobs ((work->>'render_id'))
    where work->>'kind' = 'render';
