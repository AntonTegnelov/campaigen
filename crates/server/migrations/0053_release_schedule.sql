-- One of the videos a campaign counts on most, which its schedule opens and
-- closes with.
alter table releases add column strong boolean not null default false;

-- Videos made from the same footage or story look alike.
create or replace view accepted_videos as
select r.id, r.organisation_id, r.wide, r.accepted_at,
       coalesce(c.title, n.title, y.title) as title,
       coalesce(cs.brand_id, ns.brand_id, fs.brand_id,
                (select s.brand_id from story_videos v join video_sources s on s.id = v.source_id
                 where v.story_id = y.id limit 1)) as brand_id,
       coalesce(c.source_id, n.source_id, y.film_id, y.id) as made_from
from short_renders r
left join video_cuts c on c.id = r.cut_id
left join video_sources cs on cs.id = c.source_id
left join narrations n on n.id = r.narration_id
left join video_sources ns on ns.id = n.source_id
left join stories y on y.id = r.story_id
left join video_sources fs on fs.id = y.film_id
where r.accepted_at is not null and num_nonnulls(r.cut_id, r.narration_id, r.story_id) = 1;
