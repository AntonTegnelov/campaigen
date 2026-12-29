-- A language model goes through a story's footage, video by video and a
-- window at a time, and notes the moments that show the story.
create table story_searches (
    story_id uuid primary key references stories on delete cascade,
    status text not null default 'waiting' check (status in ('waiting', 'finished', 'stopped')),
    failure text,
    asked_at timestamptz not null default now(),
    check ((status = 'stopped') = (failure is not null))
);

create index story_searches_waiting on story_searches (asked_at) where status = 'waiting';

alter table story_videos
    -- How much of the video was gone through for this story, and how much of
    -- that the model declined to look at.
    add column read_ms bigint not null default 0 check (read_ms >= 0),
    add column skipped_ms bigint not null default 0 check (skipped_ms >= 0),
    -- Checked at the end of a change, so videos can change places.
    drop constraint story_videos_story_id_position_key,
    add constraint story_videos_story_id_position_key
        unique (story_id, position) deferrable initially deferred;

create table story_moments (
    id uuid primary key default gen_random_uuid(),
    story_id uuid not null,
    source_id uuid not null,
    from_ms bigint not null check (from_ms >= 0),
    to_ms bigint not null check (to_ms > from_ms),
    -- What is seen or said.
    what text not null check (btrim(what) <> ''),
    -- How telling it is, from 1 to 3.
    worth integer not null check (worth between 1 and 3),
    -- Whether a member said it is not to be used.
    struck boolean not null default false,
    foreign key (story_id, source_id) references story_videos on delete cascade
);

create index story_moments_story on story_moments (story_id, source_id, from_ms);
