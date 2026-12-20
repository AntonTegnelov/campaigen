-- A connection started at any service's consent screen, Gmail or Twitch,
-- kept until the service sends the member's browser back.
alter table pending_mail_connections rename to pending_connections;
alter table pending_connections
    add column service text not null default 'gmail' check (service in ('gmail', 'twitch'));
alter table pending_connections alter column service drop default;

-- A Twitch account the organisation connected, which whispers are sent
-- from. Like a mailbox, it is reached with a grant only the Twitch
-- provider reads, and needs connecting again when Twitch stops accepting
-- it.
create table twitch_accounts (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    -- Twitch's stable id for the account; the login can change.
    user_id text not null check (user_id <> ''),
    login text not null check (login <> ''),
    access_grant text not null,
    needs_reconnect boolean not null default false,
    unique (organisation_id, id),
    unique (organisation_id, user_id)
);
