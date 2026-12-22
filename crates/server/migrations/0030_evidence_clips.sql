-- A stretch of a Twitch stream that counted for a confirmed deliverable,
-- clipped from its past broadcast and kept in the object store, so the
-- evidence outlives the past broadcast. A clip waits until it is kept, or
-- is lost when there is no past broadcast or clipping keeps failing. A
-- deleted deliverable leaves its clips without one until their objects are
-- deleted too.
create table evidence_clips (
    id uuid primary key,
    organisation_id uuid not null references organisations on delete cascade,
    deliverable_id uuid references deliverables on delete set null,
    stream_id text not null,
    from_seconds integer not null check (from_seconds >= 0),
    to_seconds integer not null check (to_seconds > from_seconds),
    status text not null default 'waiting' check (status in ('waiting', 'kept', 'lost')),
    object_key text,
    size_bytes bigint check (size_bytes >= 0),
    kept_at timestamptz,
    attempts integer not null default 0,
    failure text,
    created_at timestamptz not null default now(),
    check ((status = 'kept') = (num_nulls(object_key, size_bytes, kept_at) = 0)),
    check (status <> 'lost' or failure is not null),
    unique (deliverable_id, stream_id)
);

create index evidence_clips_waiting on evidence_clips (created_at) where status = 'waiting';
create index evidence_clips_orphaned on evidence_clips (id) where deliverable_id is null;
