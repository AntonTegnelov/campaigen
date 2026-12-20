-- Every message of every contact's conversation, across channels: the
-- messages filed under it, the mail one of its email addresses took part
-- in, and the whispers from one of its Twitch logins. The contact's page
-- and the reminders of what needs attention both read it, so they agree
-- on what a conversation is.
create view conversations as
select m.organisation_id, m.party_id, m.id, m.channel, m.direction, m.sent_at, m.body,
       m.logged_by, null::text as subject, m.logged_at
from messages m
union all
select ml.organisation_id, p.id, ml.id, 'email', ml.direction, ml.sent_at, ml.body,
       null, ml.subject, null
from mail ml
join parties p on p.organisation_id = ml.organisation_id
where exists (select 1 from party_identities i
              where i.party_id = p.id and i.channel = 'email'
                and lower(i.handle) = any(ml.participants))
union all
select w.organisation_id, p.id, w.id, 'twitch', 'inbound', w.sent_at, w.body,
       null, null, null
from received_whispers w
join parties p on p.organisation_id = w.organisation_id
where exists (select 1 from party_identities i
              where i.party_id = p.id and i.channel = 'twitch'
                and lower(i.handle) = w.from_login);
