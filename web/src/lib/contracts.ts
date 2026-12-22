import type { ContractStatus } from '#lib/api/generated/ContractStatus.ts';
import type { Deliverable } from '#lib/api/generated/Deliverable.ts';
import type { DeliverableKind } from '#lib/api/generated/DeliverableKind.ts';
import type { DeliverableStatus } from '#lib/api/generated/DeliverableStatus.ts';
import { formatDate } from '#lib/planning/timing.ts';

const contractStatusLabels: Record<ContractStatus, string> = {
	draft: 'Draft',
	signed: 'Signed',
	cancelled: 'Cancelled'
};

export const contractStatuses = Object.entries(contractStatusLabels).map(([value, label]) => ({
	value: value as ContractStatus,
	label
}));

export function contractStatusLabel(status: ContractStatus): string {
	return contractStatusLabels[status];
}

const deliverableKindLabels: Record<DeliverableKind, string> = {
	stream: 'Stream, checked on Twitch',
	video: 'Video, checked on YouTube',
	other: 'Something else'
};

export const deliverableKinds = Object.entries(deliverableKindLabels).map(([value, label]) => ({
	value: value as DeliverableKind,
	label
}));

const deliverableStatusLabels: Record<DeliverableStatus, string> = {
	pending: 'Not checked yet',
	verified: 'Delivered',
	missed: 'Not delivered'
};

export const deliverableStatuses = Object.entries(deliverableStatusLabels).map(
	([value, label]) => ({
		value: value as DeliverableStatus,
		label
	})
);

export function deliverableStatusLabel(status: DeliverableStatus): string {
	return deliverableStatusLabels[status];
}

/**
 * What a deliverable is, when it is due and for how long, such as
 * "Stream, due 5 March 2027, 120 minutes".
 */
export function describeDeliverable(deliverable: Deliverable): string {
	const parts: string[] = [];
	if (deliverable.kind === 'stream') {
		parts.push('stream');
	} else if (deliverable.kind === 'video') {
		parts.push('video');
	}
	if (deliverable.due_on !== null) {
		parts.push(`due ${formatDate(deliverable.due_on)}`);
	} else if (deliverable.due.kind === 'campaign_day') {
		parts.push(`due on campaign day ${String(deliverable.due.day)}`);
	} else {
		parts.push('no due date');
	}
	if (deliverable.duration_minutes !== null) {
		parts.push(`${String(deliverable.duration_minutes)} minutes`);
	}
	const text = parts.join(', ');
	return text.charAt(0).toUpperCase() + text.slice(1);
}
