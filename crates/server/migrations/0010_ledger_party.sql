-- A ledger entry can name the party the money went to or came from,
-- beside the counterparty's name as it was recorded. Because spend is a
-- fact, a party with entries cannot be deleted.
alter table ledger_entries
    add column party_id uuid,
    add foreign key (organisation_id, party_id) references parties (organisation_id, id);

create index ledger_entries_party on ledger_entries (party_id) where party_id is not null;
