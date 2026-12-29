-- A story rendered from its plan. It is watched and accepted as the short of
-- a cut is.
alter table short_renders
    add column story_id uuid,
    drop constraint short_renders_check2,
    add constraint short_renders_owner check (num_nonnulls(cut_id, narration_id, story_id) <= 1),
    add foreign key (organisation_id, story_id)
        references stories (organisation_id, id) on delete set null (story_id);

create unique index short_renders_story_finished on short_renders (story_id)
    where size_bytes is not null;
create unique index short_renders_story_unfinished on short_renders (story_id)
    where size_bytes is null;

drop index worker_jobs_render;
create index worker_jobs_render on worker_jobs ((work->>'render_id'))
    where work->>'kind' in ('render', 'narrate', 'render_story');

-- A job about a story goes with it.
alter table worker_jobs
    add column story_id uuid references stories on delete cascade;

-- The story without its captions, as a video of its own on the computer that
-- rendered it, to be narrated and cut as any other.
alter table stories
    add column film_id uuid references video_sources on delete set null;
