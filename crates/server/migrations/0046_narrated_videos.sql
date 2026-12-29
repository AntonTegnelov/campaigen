-- A narration's chosen take laid over its part of the video. It is rendered,
-- watched and accepted as the short of a cut is, and belongs to a narration
-- in place of a cut.
alter table short_renders
    add column narration_id uuid,
    -- Whether it is framed wide in place of upright.
    add column wide boolean not null default false,
    -- Whether the video's own sound is heard low beneath the narration.
    add column original_sound boolean not null default false,
    add check (num_nonnulls(cut_id, narration_id) <= 1),
    add check (not wide or crop_at is null),
    add foreign key (organisation_id, narration_id)
        references narrations (organisation_id, id) on delete set null (narration_id);

create unique index short_renders_narration_finished on short_renders (narration_id)
    where size_bytes is not null;
create unique index short_renders_narration_unfinished on short_renders (narration_id)
    where size_bytes is null;

drop index worker_jobs_render;
create index worker_jobs_render on worker_jobs ((work->>'render_id'))
    where work->>'kind' in ('render', 'narrate');

-- The language a take is spoken in, as its guide was.
alter table narration_takes
    add column language text not null default 'auto' check (language ~ '^([a-z]{2,3}|auto)$');
