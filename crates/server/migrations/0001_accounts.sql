create table organisations (
    id uuid primary key default gen_random_uuid(),
    name text not null unique check (btrim(name) <> ''),
    created_at timestamptz not null default now()
);

create table users (
    id uuid primary key default gen_random_uuid(),
    email text not null unique check (email = lower(btrim(email)) and email like '%_@_%'),
    -- The Google account's stable `sub` claim, bound on first sign-in.
    google_subject text unique,
    created_at timestamptz not null default now()
);

create table memberships (
    organisation_id uuid not null references organisations (id) on delete cascade,
    user_id uuid not null references users (id) on delete cascade,
    created_at timestamptz not null default now(),
    primary key (organisation_id, user_id)
);

create table pending_sign_ins (
    csrf_state text primary key,
    secret text not null,
    expires_at timestamptz not null
);

create table sessions (
    token_hash bytea primary key,
    user_id uuid not null references users (id) on delete cascade,
    active_organisation_id uuid,
    expires_at timestamptz not null,
    created_at timestamptz not null default now(),
    -- The active organisation is always one the user is a member of; losing
    -- the membership clears it rather than leaving a dangling grant.
    foreign key (active_organisation_id, user_id)
        references memberships (organisation_id, user_id)
        on delete set null (active_organisation_id)
);

create index sessions_user_id on sessions (user_id);
