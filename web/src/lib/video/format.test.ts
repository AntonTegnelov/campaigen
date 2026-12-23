import assert from 'node:assert/strict';
import { test } from 'node:test';
import { clock, moment, parseMoment } from './format.ts';

void test('moments are read as they are shown', () => {
	for (const milliseconds of [0, 3_500, 723_400, 3_599_900, 36_330_100]) {
		assert.equal(parseMoment(moment(milliseconds)), milliseconds);
	}
});

void test('moments show hours only when there are some', () => {
	assert.equal(clock(330_000), '5:30');
	assert.equal(clock(36_330_000), '10:05:30');
	assert.equal(moment(723_460), '12:03.5');
});

void test('nothing else is read as a moment', () => {
	for (const text of ['', '12', '12:3', '12:60', 'a:03', '1:2:3:04']) {
		assert.equal(parseMoment(text), null);
	}
});
