-- What a deliverable is, which decides how it is checked: a stream by the
-- minutes sampled on Twitch, a video by the uploads kept from YouTube, and
-- anything else by a member alone. A deliverable with a length was a stream
-- until now; any other was not checked.
alter table deliverables
    add column kind text not null default 'other' check (kind in ('stream', 'video', 'other'));

update deliverables set kind = 'stream' where duration_minutes is not null;

alter table deliverables alter column kind drop default;
