-- A video a worker registered. The file stays on the worker's computer, and
-- so does its path; the server knows it by a hash of its content.
create table video_sources (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    brand_id uuid not null,
    -- Which worker has the file; null once that worker was removed.
    worker_id uuid,
    name text not null check (btrim(name) <> ''),
    content_hash text not null check (content_hash ~ '^[0-9a-f]{64}$'),
    duration_ms bigint not null check (duration_ms > 0),
    -- As it is shown, after any rotation.
    width integer not null check (width > 0),
    height integer not null check (height > 0),
    -- Frames a second as a fraction, since 29.97 is 30000/1001.
    frame_rate_numerator integer not null check (frame_rate_numerator > 0),
    frame_rate_denominator integer not null check (frame_rate_denominator > 0),
    has_sound boolean not null,
    created_at timestamptz not null default now(),
    unique (organisation_id, id),
    unique (organisation_id, content_hash),
    foreign key (organisation_id, brand_id) references brands (organisation_id, id),
    foreign key (organisation_id, worker_id)
        references workers (organisation_id, id) on delete set null (worker_id)
);

create index video_sources_brand on video_sources (brand_id);
create index video_sources_worker on video_sources (worker_id) where worker_id is not null;
