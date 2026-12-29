-- A story's edit plan: its parts in order, proposed by a language model and
-- corrected by a member.
create table story_plans (
    story_id uuid primary key references stories on delete cascade,
    status text not null default 'waiting' check (status in ('waiting', 'finished', 'stopped')),
    failure text,
    -- What the member asked to be different.
    comment text not null default '',
    asked_at timestamptz not null default now(),
    check ((status = 'stopped') = (failure is not null))
);

create index story_plans_waiting on story_plans (asked_at) where status = 'waiting';

create table story_parts (
    id uuid primary key default gen_random_uuid(),
    story_id uuid not null references stories on delete cascade,
    position integer not null check (position >= 0),
    -- A stretch of footage or a graphic.
    content jsonb not null,
    -- The footage's video, which the part goes with.
    source_id uuid references video_sources on delete cascade,
    -- What is said or written over it.
    line text not null default '',
    -- Whether a member made or changed it, so another plan leaves it alone.
    edited boolean not null default false,
    unique (story_id, position) deferrable initially deferred
);
