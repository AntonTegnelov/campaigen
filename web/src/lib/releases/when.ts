import type { ProposedPlacement } from '#lib/api/generated/ProposedPlacement.ts';
import type { Release } from '#lib/api/generated/Release.ts';
import { formatDate, formatWeekday } from '#lib/planning/timing.ts';

function describe(date: string | null, day: number | null, at: string | null): string {
	const time = at === null ? '' : ` at ${at}`;
	if (date !== null) {
		return `${formatWeekday(date)} ${formatDate(date)}${time}`;
	}
	return `${day === null ? 'No day yet' : `Campaign day ${String(day)}`}${time}`;
}

/** When a release is to be published, as far as that is known. */
export function whenReleased(release: Release): string {
	const day = release.due.kind === 'campaign_day' ? release.due.day : null;
	return describe(release.due_on, day, release.at);
}

/** When a release would be published. */
export function whenPlaced(change: ProposedPlacement): string {
	return describe(change.on, change.day, change.at);
}
