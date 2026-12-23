-- An account on an ad platform (Google Ads) whose spend the organisation
-- reads. One consent can connect several accounts, each kept with the grant
-- it is reached with, which only the platform's adapter reads.
create table ad_accounts (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    -- The platform's stable id for the account; the name can change.
    external_id text not null check (external_id <> ''),
    name text not null check (name <> ''),
    -- What the platform bills the account in.
    currency text not null check (currency ~ '^[A-Z]{3}$'),
    access_grant text not null,
    needs_reconnect boolean not null default false,
    unique (organisation_id, id),
    unique (organisation_id, external_id)
);

alter table pending_connections
    drop constraint pending_connections_service_check,
    add constraint pending_connections_service_check
        check (service in ('gmail', 'twitch', 'google_ads'));
