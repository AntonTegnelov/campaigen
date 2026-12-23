-- A budget change the daily planning run proposes has no member as its
-- author, as with the drafts the run makes.
alter table ad_budget_changes alter column created_by drop not null;

alter table ad_campaigns
    -- Whether the platform runs it, rather than having it paused, when its
    -- account was last read.
    add column running boolean not null default false,
    -- When the planning run last proposed a budget for it, so it does not
    -- repeat daily what a member turned down.
    add column run_proposed_on date;
