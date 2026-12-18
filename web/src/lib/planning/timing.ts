import type { Campaign } from '#lib/api/generated/Campaign.ts';
import type { Phase } from '#lib/api/generated/Phase.ts';

const dateFormat = new Intl.DateTimeFormat(undefined, {
	day: 'numeric',
	month: 'short',
	year: 'numeric'
});

/** Formats an ISO calendar date (`2027-03-01`) without shifting time zones. */
export function formatDate(isoDate: string): string {
	const [year, month, day] = isoDate.split('-').map(Number);
	return dateFormat.format(new Date(year, month - 1, day));
}

function days(count: number): string {
	return count === 1 ? '1 day' : `${String(count)} days`;
}

/** One line saying what is known about when the campaign runs. */
export function describeTiming(campaign: Campaign): string {
	const timing = campaign.timing;
	switch (timing.kind) {
		case 'dated':
			return campaign.ends_on === null
				? `From ${formatDate(timing.starts_on)}, length not set`
				: `${formatDate(timing.starts_on)} to ${formatDate(campaign.ends_on)}`;
		case 'duration_only':
			return `${days(timing.duration_days)}, no date yet`;
		case 'undated':
			return 'No date or length yet';
	}
}

/** One line saying where a phase sits in its campaign. */
export function describePhase(phase: Phase): string {
	if (phase.starts_on !== null) {
		return phase.ends_on === null
			? `From ${formatDate(phase.starts_on)}`
			: `${formatDate(phase.starts_on)} to ${formatDate(phase.ends_on)}`;
	}
	if (phase.start_day !== null) {
		return phase.length_days === null
			? `From day ${String(phase.start_day)}`
			: `Day ${String(phase.start_day)} to ${String(phase.start_day + phase.length_days - 1)}`;
	}
	return phase.length_days === null
		? 'Not placed yet'
		: `${days(phase.length_days)}, not placed yet`;
}
