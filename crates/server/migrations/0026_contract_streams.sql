-- A contract keeps when it was signed: what its party streams from then on
-- can deliver it.
alter table contracts add column signed_at timestamptz;
update contracts set signed_at = created_at where status = 'signed';
alter table contracts add check ((status = 'signed') = (signed_at is not null));

-- The broadcast a sample belongs to and when it started, as Twitch tells
-- them; samples taken before these were kept have neither.
alter table stream_samples add column stream_id text, add column started_at timestamptz;

create index stream_samples_stream on stream_samples (channel_id, stream_id);
