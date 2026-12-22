-- The uploads of the YouTube channels of creators under contract, kept with
-- their descriptions as the daily scan reads them, so that an upload stays
-- evidence once it is no longer among the channel's latest.
create table youtube_uploads (
    video_id text primary key,
    channel_id text not null references youtube_channels on delete cascade,
    title text not null,
    description text not null,
    published_at timestamptz not null,
    kept_at timestamptz not null default now()
);

create index youtube_uploads_channel on youtube_uploads (channel_id, published_at);
