-- A mailbox the organisation has connected, such as the studio's Gmail
-- account. The cursor is the provider's position after the last mail
-- fetched; it moves in the same transaction as the mail it covers.
create table mailboxes (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    address text not null check (address = lower(btrim(address)) and address <> ''),
    sync_cursor text,
    unique (organisation_id, id),
    unique (organisation_id, address)
);

-- Mail fetched from a mailbox, kept once however often it is fetched. A
-- contact's conversation includes every mail whose other participants
-- include one of the contact's email addresses, so mail from an address no
-- contact has yet joins the conversation once a contact gets the address.
create table mail (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null,
    mailbox_id uuid not null,
    provider_id text not null,
    direction text not null check (direction in ('inbound', 'outbound')),
    -- Every lower-cased address on the mail except the mailbox's own.
    participants text[] not null,
    subject text not null,
    body text not null,
    sent_at timestamptz not null,
    foreign key (organisation_id, mailbox_id)
        references mailboxes (organisation_id, id) on delete cascade,
    unique (mailbox_id, provider_id)
);

create index mail_participants on mail using gin (participants);
