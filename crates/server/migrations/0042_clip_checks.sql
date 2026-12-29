-- A kept clip compared with its contract's terms by a language model, once
-- a worker has gone through it: first a window at a time, which leaves
-- observations, and then as a whole, which leaves findings.
create table clip_checks (
    clip_id uuid primary key references clip_readings on delete cascade,
    status text not null default 'waiting' check (status in ('waiting', 'finished', 'stopped')),
    failure text,
    done_ms bigint not null default 0 check (done_ms >= 0),
    -- How much of the clip the model declined to look at.
    skipped_ms bigint not null default 0 check (skipped_ms >= 0),
    -- What the clip was compared with so far, so that a change of the terms
    -- meanwhile does not count for a part only. Null until a window was
    -- looked at.
    agreement jsonb,
    asked_at timestamptz not null default now(),
    check ((status = 'stopped') = (failure is not null)),
    check (done_ms = 0 or agreement is not null)
);

create index clip_checks_waiting on clip_checks (asked_at) where status = 'waiting';

-- What was seen or heard that has to do with the terms, and when.
create table clip_observations (
    clip_id uuid not null references clip_checks on delete cascade,
    position integer not null check (position >= 0),
    at_ms bigint not null check (at_ms >= 0),
    what text not null check (btrim(what) <> ''),
    primary key (clip_id, position)
);

-- What the clip shows about one term. It becomes part of the deliverable's
-- evidence only when a member confirms it.
create table clip_findings (
    id uuid primary key default gen_random_uuid(),
    clip_id uuid not null references clip_checks on delete cascade,
    position integer not null check (position >= 0),
    term text not null check (btrim(term) <> ''),
    verdict text not null check (verdict in ('met', 'not_seen', 'unclear')),
    why text not null,
    -- The positions of the observations it rests on.
    observations integer[] not null,
    status text not null default 'proposed'
        check (status in ('proposed', 'confirmed', 'dismissed')),
    decided_by uuid references users on delete set null,
    decided_at timestamptz,
    check ((status = 'proposed') = (decided_at is null)),
    unique (clip_id, position)
);
