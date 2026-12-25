-- Whether a narration's script is that of the story its video was rendered
-- from, which it follows until a member writes another.
alter table narrations add column from_story boolean not null default false;
