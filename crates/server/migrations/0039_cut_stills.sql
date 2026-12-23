-- One small still frame of a proposed cut, from its middle, so a member
-- sees what the cut shows. It goes with the cut, and one from where the
-- middle no longer is is taken anew.
create table cut_stills (
    cut_id uuid primary key references video_cuts on delete cascade,
    at_ms bigint not null,
    jpeg bytea not null check (octet_length(jpeg) between 1 and 300000)
);
