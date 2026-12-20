-- A draft the planning agent writes has no member as its author.
alter table mail_drafts alter column created_by drop not null;
alter table whisper_drafts alter column created_by drop not null;

-- When the daily planning run made the task to follow up an overdue
-- deliverable, so it makes one only once, even after the task is deleted.
alter table deliverables add column overdue_task_made_at timestamptz;

-- The daily planning run of each organisation, one a day.
create table planning_runs (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    ran_on date not null,
    started_at timestamptz not null default now(),
    finished_at timestamptz,
    unique (organisation_id, ran_on)
);

-- What a run did for each contact that needed attention.
create table planning_run_contacts (
    run_id uuid not null references planning_runs on delete cascade,
    party_id uuid not null references parties on delete cascade,
    -- mail or whisper: a draft was written; no_channel: there was nothing
    -- to send it on; failed: the agent wrote no usable draft.
    outcome text not null check (outcome in ('mail', 'whisper', 'no_channel', 'failed')),
    detail text not null default '',
    -- When the contact's last message was sent, so a draft answers it only
    -- once; null for a contact who has not written.
    answers_through timestamptz,
    primary key (run_id, party_id)
);

create index planning_run_contacts_party on planning_run_contacts (party_id);
