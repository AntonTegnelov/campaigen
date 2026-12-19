-- A mail written to a contact that waits for a member's approval before it
-- is sent. Approving moves it to "sending" before the provider is called,
-- in a single conditional update, so one approval sends it once however
-- often it is approved. A send that fails leaves it "failed", with the
-- reason, and a send the provider did not confirm leaves it "unconfirmed",
-- until a member approves it again.
create table mail_drafts (
    id uuid primary key default gen_random_uuid(),
    organisation_id uuid not null references organisations on delete cascade,
    party_id uuid not null,
    mailbox_id uuid not null,
    recipient text not null,
    subject text not null,
    body text not null check (btrim(body) <> ''),
    status text not null default 'awaiting_approval'
        check (status in ('awaiting_approval', 'sending', 'sent', 'failed', 'unconfirmed')),
    failure text,
    created_by uuid not null references users,
    created_at timestamptz not null default now(),
    approved_by uuid references users,
    -- The mail it became, once sent.
    mail_id uuid references mail on delete set null,
    foreign key (organisation_id, party_id)
        references parties (organisation_id, id) on delete cascade,
    foreign key (organisation_id, mailbox_id)
        references mailboxes (organisation_id, id) on delete cascade
);

create index mail_drafts_party on mail_drafts (party_id, created_at);
