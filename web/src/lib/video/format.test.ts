import { describe, expect, it } from 'vitest';
import { clock, moment, parseMoment } from './format.ts';

describe('moments of a video', () => {
	it('are read as they are shown', () => {
		for (const milliseconds of [0, 3_500, 723_400, 3_599_900, 36_330_100]) {
			expect(parseMoment(moment(milliseconds))).toBe(milliseconds);
		}
	});

	it('are shown with hours only when there are some', () => {
		expect(clock(330_000)).toBe('5:30');
		expect(clock(36_330_000)).toBe('10:05:30');
		expect(moment(723_460)).toBe('12:03.5');
	});

	it('are not read from anything else', () => {
		for (const text of ['', '12', '12:3', '12:60', 'a:03', '1:2:3:04']) {
			expect(parseMoment(text)).toBeNull();
		}
	});
});
