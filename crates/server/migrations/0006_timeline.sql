-- A pinned campaign or task stays where a person put it: the timeline does
-- not move it until it is unpinned, and later generated schedules leave it
-- alone.
alter table campaigns add column pinned boolean not null default false;
alter table tasks add column pinned boolean not null default false;

-- Plan dates stay within the years 2000 to 2200, also where a pinned task's
-- campaign day is turned into the date it fell on.
alter table tasks add check (due_on between '2000-01-01' and '2200-12-31');

-- The hand-chosen order of a brand's duration-only campaigns in the
-- timeline's unscheduled lane. Campaigns never placed sort after the
-- placed ones, by name.
alter table campaigns add column lane_position integer;
