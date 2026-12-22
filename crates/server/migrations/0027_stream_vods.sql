-- The past broadcast Twitch keeps of a stream of a creator under contract,
-- looked up once after the stream ended. A stream whose channel keeps no
-- past broadcasts has a row without a video, so it is not asked about again.
create table stream_vods (
    stream_id text primary key,
    channel_id text not null references tracked_channels on delete cascade,
    video_id text,
    url text,
    created_at timestamptz,
    looked_up_at timestamptz not null default now(),
    check (num_nulls(video_id, url, created_at) in (0, 3))
);
