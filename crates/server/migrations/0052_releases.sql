alter table short_renders add unique (organisation_id, id);

-- The videos that can be released: accepted, and still what a cut, a
-- narration or a story is rendered as.
create view accepted_videos as
select r.id, r.organisation_id, r.wide, r.accepted_at,
       coalesce(c.title, n.title, y.title) as title,
       coalesce(cs.brand_id, ns.brand_id, fs.brand_id,
                (select s.brand_id from story_videos v join video_sources s on s.id = v.source_id
                 where v.story_id = y.id limit 1)) as brand_id
from short_renders r
left join video_cuts c on c.id = r.cut_id
left join video_sources cs on cs.id = c.source_id
left join narrations n on n.id = r.narration_id
left join video_sources ns on ns.id = n.source_id
left join stories y on y.id = r.story_id
left join video_sources fs on fs.id = y.film_id
where r.accepted_at is not null and num_nonnulls(r.cut_id, r.narration_id, r.story_id) = 1;

-- A video of a campaign to be published on a platform. As with a task, the
-- day it is due on is a date or a day of the campaign.
create table releases (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations (id) on delete cascade,
    campaign_id uuid not null,
    -- Null once the video is deleted.
    video_id uuid,
    platform text not null check (platform in ('youtube', 'tiktok', 'instagram', 'x')),
    title text not null check (btrim(title) <> ''),
    text text not null default '',
    due_on date check (due_on between '2000-01-01' and '2200-12-31'),
    due_day integer check (due_day between 1 and 65535),
    -- On the clock where the members are.
    at time,
    pinned boolean not null default false,
    -- Where it was published, once it was.
    link text,
    published_at timestamptz,
    created_at timestamptz not null default now(),
    check (num_nonnulls(due_on, due_day) <= 1),
    check ((link is null) = (published_at is null)),
    unique (campaign_id, video_id, platform),
    foreign key (organisation_id, campaign_id)
        references campaigns (organisation_id, id) on delete cascade,
    foreign key (organisation_id, video_id)
        references short_renders (organisation_id, id) on delete set null (video_id)
);

create index releases_video on releases (video_id) where video_id is not null;
