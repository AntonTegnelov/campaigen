-- A narration's script read aloud by a computer's voice, which times it for
-- the person who records it. It is about the script it was read from, so it
-- goes when the script changes.
create table narration_guides (
    narration_id uuid primary key references narrations on delete cascade,
    language text not null check (language ~ '^[a-z]{2,3}$'),
    -- An MP4 file of sound.
    sound bytea not null check (octet_length(sound) between 1 and 1400000),
    -- Each line with its words, and when they are said.
    lines jsonb not null
);

-- A job about a narration goes with it.
alter table worker_jobs
    add column narration_id uuid references narrations on delete cascade;

create index worker_jobs_narration on worker_jobs (narration_id, created_at)
    where narration_id is not null;

-- Programs only some work takes are marked as optional.
create or replace view equipped_workers as
select w.id, w.organisation_id
from workers w
left join lateral (select outcome from worker_jobs
                   where for_worker_id = w.id and work->>'kind' = 'check_tools'
                     and status = 'done'
                   order by ended_at desc limit 1) found on true
where not exists (select 1 from jsonb_array_elements(found.outcome->'tools') tool
                  where tool->>'version' is null
                    and not coalesce((tool->>'optional')::boolean, false));

-- The equipped workers whose last check also found a voice to read with.
create view speaking_workers as
select w.id, w.organisation_id
from equipped_workers w
cross join lateral (select outcome from worker_jobs
                    where for_worker_id = w.id and work->>'kind' = 'check_tools'
                      and status = 'done'
                    order by ended_at desc limit 1) found
where (select count(*) from jsonb_array_elements(found.outcome->'tools') tool
       where tool->>'name' in ('sherpa-onnx', 'guide voice')
         and tool->>'version' is not null) = 2;
