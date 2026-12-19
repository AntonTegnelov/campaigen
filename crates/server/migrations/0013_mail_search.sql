-- Full-text search over synced mail, subject and text together, with the
-- same configuration as the search over logged messages.
create index mail_search on mail
    using gin (to_tsvector('simple', subject || ' ' || body));
