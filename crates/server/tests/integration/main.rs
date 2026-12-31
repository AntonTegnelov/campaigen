//! The server's integration tests, as one program.
//!
//! Each file directly under `tests/` would become a program of its own that
//! links the whole server again. A new test file goes in this folder and is
//! listed here; a file that is not listed does not run.

mod accounts;
mod ad_accounts;
mod ad_budgets;
mod ad_pacing;
mod ad_spend;
mod attention;
mod channels;
mod checks;
mod claude_agent;
mod clips;
mod contacts;
mod contracts;
mod corrections;
mod cuts;
mod discord;
mod discord_api;
mod discord_servers;
mod discovery;
mod films;
mod gmail;
mod google;
mod google_ads;
mod guides;
mod helix;
mod helix_directory;
mod inbox;
mod mail;
mod mail_connection;
mod moments;
mod money;
mod narrated;
mod narrations;
mod outbound;
mod phases_groups;
mod planning;
mod planning_run;
mod plans;
mod readings;
mod received_whispers;
mod releases;
mod sampling;
mod scanning;
mod search;
mod shorts;
mod stills;
mod stories;
mod suggestions;
mod support;
mod takes;
mod tasks;
mod timeline;
mod transcripts;
mod twitch;
mod verification;
mod video_sources;
mod whispers;
mod workers;
mod youtube_deliverables;
mod youtube_directory;
mod youtube_suggestions;
