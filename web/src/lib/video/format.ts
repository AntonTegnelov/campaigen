import type { TranscriptSummary } from '#lib/api/generated/TranscriptSummary.ts';

/** A length or a moment, such as "10:05:30", or "5:30" under an hour. */
export function clock(milliseconds: number): string {
	const seconds = Math.floor(milliseconds / 1000);
	const two = (value: number) => String(value).padStart(2, '0');
	const minutes = Math.floor(seconds / 60);
	return minutes < 60
		? `${String(minutes)}:${two(seconds % 60)}`
		: `${String(Math.floor(minutes / 60))}:${two(minutes % 60)}:${two(seconds % 60)}`;
}

/** A moment to a tenth of a second, such as "12:03.5", as `parseMoment` reads it. */
export function moment(milliseconds: number): string {
	const tenths = Math.round(milliseconds / 100);
	return `${clock(tenths * 100)}.${String(tenths % 10)}`;
}

/** The milliseconds of a moment typed as "12:03.5" or "1:02:03"; null when it is not one. */
export function parseMoment(text: string): number | null {
	const match = /^(?:(\d+):)?(\d{1,2}):([0-5]\d)(?:[.,](\d))?$/.exec(text.trim());
	if (match === null) {
		return null;
	}
	const [, hours = '0', minutes, seconds, tenth = '0'] = match;
	return (
		(Number(hours) * 3600 + Number(minutes) * 60 + Number(seconds)) * 1000 + Number(tenth) * 100
	);
}

/** The languages a video can be said to be spoken in. */
export const languages = [
	{ code: 'en', name: 'English' },
	{ code: 'sv', name: 'Swedish' },
	{ code: 'auto', name: 'Find out' }
];

/** A language's name in English, or its code when it has none. */
export function languageName(code: string): string {
	return new Intl.DisplayNames('en', { type: 'language' }).of(code) ?? code;
}

/** How far a transcript has come, such as "Transcribed up to 10:00 of 25:00". */
export function describeTranscript(transcript: TranscriptSummary, durationMs: number): string {
	const upTo = `${clock(transcript.done_ms)} of ${clock(durationMs)}`;
	switch (transcript.state.kind) {
		case 'finished':
			return transcript.language === 'auto'
				? 'Transcribed, but nobody speaks in it'
				: `Transcribed, in ${languageName(transcript.language)}`;
		case 'working':
			return `Being transcribed, ${upTo} done`;
		case 'stopped':
			return `Transcribing stopped at ${upTo}: ${transcript.state.reason}`;
	}
}
