-- When a schedule was last taken for the campaign's releases, or kept as it
-- was, and the first day the campaign had then, if any. Another first day
-- since means other weekdays, so a schedule is proposed again.
alter table campaigns
    add column scheduled_at timestamptz,
    add column scheduled_start date,
    add check (scheduled_start is null or scheduled_at is not null);
