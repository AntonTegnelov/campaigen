import type { Campaign } from '#lib/api/generated/Campaign.ts';
import type { Due } from '#lib/api/generated/Due.ts';
import type { Phase } from '#lib/api/generated/Phase.ts';

const dateFormat = new Intl.DateTimeFormat(undefined, {
	day: 'numeric',
	month: 'short',
	year: 'numeric'
});

const weekdayFormat = new Intl.DateTimeFormat(undefined, { weekday: 'short' });

/** Formats an ISO calendar date (`2027-03-01`) without shifting time zones. */
export function formatDate(isoDate: string): string {
	return dateFormat.format(localDate(isoDate));
}

/** The short name of an ISO calendar date's weekday. */
export function formatWeekday(isoDate: string): string {
	return weekdayFormat.format(localDate(isoDate));
}

function localDate(isoDate: string): Date {
	const [year, month, day] = isoDate.split('-').map(Number);
	return new Date(year, month - 1, day);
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

/** What a form holds of when something is due, the fields not shown too. */
export interface DueChoice {
	kind: Due['kind'];
	on: string;
	day: number | null;
}

export function dueChoice(due: Due = { kind: 'unscheduled' }): DueChoice {
	return {
		kind: due.kind,
		on: due.kind === 'date' ? due.on : '',
		day: due.kind === 'campaign_day' ? due.day : null
	};
}

/** When it is due as chosen; null while that is not filled in. */
export function chosenDue({ kind, on, day }: DueChoice): Due | null {
	switch (kind) {
		case 'unscheduled':
			return { kind };
		case 'date':
			return on === '' ? null : { kind, on };
		case 'campaign_day':
			return day !== null && Number.isInteger(day) && day >= 1 && day <= 65535
				? { kind, day }
				: null;
	}
}
