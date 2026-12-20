import type { Author } from '#lib/api/generated/Author.ts';
import type { DraftStatus } from '#lib/api/generated/DraftStatus.ts';
import type { Channel } from '#lib/api/generated/Channel.ts';
import type { Identity } from '#lib/api/generated/Identity.ts';
import type { PartyKind } from '#lib/api/generated/PartyKind.ts';
import type { PipelineStage } from '#lib/api/generated/PipelineStage.ts';

const stageLabels: Record<PipelineStage, string> = {
	lead: 'Lead',
	contacted: 'Contacted',
	negotiating: 'Negotiating',
	signed: 'Signed',
	delivered: 'Delivered',
	declined: 'Declined'
};

/** The pipeline stages in the order a party moves through them. */
export const pipelineStages = Object.entries(stageLabels).map(([value, label]) => ({
	value: value as PipelineStage,
	label
}));

const channelLabels: Record<Channel, string> = {
	email: 'Email',
	twitch: 'Twitch',
	discord: 'Discord',
	youtube: 'YouTube',
	other: 'Other'
};

export function channelLabel(channel: Channel): string {
	return channelLabels[channel];
}

export const channels = Object.entries(channelLabels).map(([value, label]) => ({
	value: value as Channel,
	label
}));

const kindLabels: Record<PartyKind, string> = {
	person: 'Person',
	company: 'Company'
};

export const partyKinds = Object.entries(kindLabels).map(([value, label]) => ({
	value: value as PartyKind,
	label
}));

export function kindLabel(kind: PartyKind): string {
	return kindLabels[kind];
}

const dateTimeFormat = new Intl.DateTimeFormat(undefined, {
	dateStyle: 'medium',
	timeStyle: 'short'
});

/** A moment in the user's own time zone, such as "Feb 1, 2027, 6:30 PM". */
export function formatDateTime(iso: string): string {
	return dateTimeFormat.format(new Date(iso));
}

/** Who wrote a draft, as "written by" reads it. */
export function describeAuthor(author: Author): string {
	return author.kind === 'member' ? author.email : 'the planning agent';
}

export function describeIdentity(identity: Identity): string {
	return `${channelLabels[identity.channel]}: ${identity.handle}`;
}

/** How a draft's status reads, for mail and whispers alike. */
export const draftStatusLabels: Record<DraftStatus, string> = {
	awaiting_approval: 'Awaiting approval',
	sending: 'Sending',
	failed: 'Not sent',
	unconfirmed: 'May have been sent'
};

/** The button that approves a draft in each status. */
export const sendLabels: Record<DraftStatus, string> = {
	awaiting_approval: 'Approve and send',
	sending: 'Sending',
	failed: 'Send again',
	unconfirmed: 'Send anyway'
};
