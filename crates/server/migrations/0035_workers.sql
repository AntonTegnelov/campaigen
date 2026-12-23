-- A program on a team member's machine that does the organisation's video
-- jobs. It signs in with a token of its own, kept as a hash.
create table workers (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    name text not null check (btrim(name) <> ''),
    token_hash bytea not null unique,
    created_by uuid not null references users,
    created_at timestamptz not null default now(),
    last_seen_at timestamptz,
    unique (organisation_id, id)
);

-- A job for a worker. A claim names one try: a worker reports by it, and a
-- job that is claimed again has another, so a report from an earlier try is
-- refused.
create table worker_jobs (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    -- The only worker that can do it; null when any of the organisation's
    -- can.
    for_worker_id uuid,
    work jsonb not null,
    status text not null default 'waiting'
        check (status in ('waiting', 'claimed', 'done', 'failed')),
    claim_id uuid unique,
    claimed_by uuid,
    heard_at timestamptz,
    -- Claims in a row that ended without a result or progress.
    fruitless_claims integer not null default 0,
    outcome jsonb,
    failure text,
    created_at timestamptz not null default now(),
    ended_at timestamptz,
    check ((status = 'claimed') = (claim_id is not null)),
    check ((claim_id is null) = (claimed_by is null) and (claim_id is null) = (heard_at is null)),
    check ((status = 'done') = (outcome is not null)),
    check ((status = 'failed') = (failure is not null)),
    check ((status in ('done', 'failed')) = (ended_at is not null)),
    foreign key (organisation_id, for_worker_id)
        references workers (organisation_id, id) on delete cascade,
    foreign key (organisation_id, claimed_by) references workers (organisation_id, id)
);

create index worker_jobs_open on worker_jobs (organisation_id, created_at)
    where status in ('waiting', 'claimed');
create index worker_jobs_for_worker on worker_jobs (for_worker_id, created_at);
