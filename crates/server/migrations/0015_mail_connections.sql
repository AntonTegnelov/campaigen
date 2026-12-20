-- A mailbox is reached with the access a member granted when connecting
-- it. The grant is opaque here: the mail provider seals it, so a copy of
-- the database gives no access to the mailbox. A mailbox whose grant the
-- provider no longer accepts needs a member to connect it again.
alter table mailboxes
    add column access_grant text not null,
    add column needs_reconnect boolean not null default false;

-- A connection a member started at the mail provider's consent screen,
-- kept until the provider sends their browser back.
create table pending_mail_connections (
    csrf_state text primary key,
    organisation_id uuid not null references organisations on delete cascade,
    user_id uuid not null references users on delete cascade,
    secret text not null,
    expires_at timestamptz not null
);
