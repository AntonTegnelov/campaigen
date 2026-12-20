-- Every message of every contact's conversation, across channels: the
-- messages filed under it, the mail one of its email addresses took part
-- in, and the whispers from one of its Twitch logins. The contact's page
-- and the reminders of what needs attention both read it, so they agree
-- on what a conversation is. Mail and whispers are reached from the
-- contact's identities, so the participants and sender indexes serve the
-- lookups.
create view conversations as
select m.organisation_id, m.party_id, m.id, m.channel, m.direction, m.sent_at, m.body,
       m.logged_by, null::text as subject, m.logged_at
from messages m
union all
select ml.organisation_id, taken.party_id, ml.id, 'email', ml.direction, ml.sent_at, ml.body,
       null, ml.subject, null
from (
    -- A contact with two addresses on one mail takes part in it once.
    select distinct i.party_id, ml.id as mail_id
    from party_identities i
    join mail ml on ml.organisation_id = i.organisation_id
                and ml.participants @> array[lower(i.handle)]
    where i.channel = 'email'
) taken
join mail ml on ml.id = taken.mail_id
union all
select w.organisation_id, i.party_id, w.id, 'twitch', 'inbound', w.sent_at, w.body,
       null, null, null
from party_identities i
join received_whispers w on w.organisation_id = i.organisation_id
                        and w.from_login = lower(i.handle)
where i.channel = 'twitch';
