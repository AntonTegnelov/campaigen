-- Full-text search over the conversations with contacts. The "simple"
-- configuration does no stemming: messages arrive in several languages,
-- and a stemmer for one would mangle words of the others.
create index messages_search on messages
    using gin (to_tsvector('simple', body));
