-- A pinned campaign or task stays where a person put it: the timeline does
-- not move it until it is unpinned, and later generated schedules leave it
-- alone.
alter table campaigns add column pinned boolean not null default false;
alter table tasks add column pinned boolean not null default false;

-- The hand-chosen order of a brand's duration-only campaigns in the
-- timeline's unscheduled lane. Campaigns never placed sort after the
-- placed ones, by name.
alter table campaigns add column lane_position integer;
