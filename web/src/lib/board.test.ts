import assert from 'node:assert/strict';
import { test } from 'node:test';
import { BoardRequests } from './board.ts';

/** A server answer the test settles by hand, to order answers at will. */
class Pending<T> {
	readonly promise: Promise<T>;
	resolve!: (value: T) => void;
	reject!: (cause: Error) => void;

	constructor() {
		this.promise = new Promise<T>((resolve, reject) => {
			this.resolve = resolve;
			this.reject = reject;
		});
	}
}

/** A page whose reads are answered in the order the test chooses. */
function fakePage() {
	const reads: Pending<string>[] = [];
	const page = {
		shown: null as string | null,
		error: null as string | null,
		busy: false,
		reads,
		requests: new BoardRequests<string>({
			read: () => {
				const pending = new Pending<string>();
				reads.push(pending);
				return pending.promise;
			},
			organisation: () => 'organisation',
			show: (board) => {
				page.shown = board;
			},
			showError: (message) => {
				page.error = message;
			},
			setBusy: (busy) => {
				page.busy = busy;
			}
		})
	};
	return page;
}

async function settle(): Promise<void> {
	await new Promise((resolve) => setTimeout(resolve, 0));
}

void test('an answer to an older request does not overwrite a newer one', async () => {
	const page = fakePage();
	const older = new Pending<string>();
	const newer = new Pending<string>();

	void page.requests.save(() => older.promise);
	void page.requests.save(() => newer.promise);
	newer.resolve('newer');
	await settle();
	older.resolve('older');
	await settle();

	assert.equal(page.shown, 'newer');
});

void test('a failed change shows its error and the board as it stands', async () => {
	const page = fakePage();

	const changing = page.requests.change(() => Promise.reject(new Error('gone')));
	await changing;
	page.reads[0]?.resolve('fresh');
	await settle();

	assert.deepEqual([page.error, page.shown, page.busy], ['gone', 'fresh', false]);
});

void test('a failed save still brings the page up to date when it overtook a refresh', async () => {
	const page = fakePage();
	await page.requests.change(() => Promise.reject(new Error('gone')));

	const saving = page.requests.save(() => Promise.reject(new Error('refused')));
	await assert.rejects(saving, /refused/);
	for (const read of page.reads) {
		read.resolve('fresh');
	}
	await settle();

	assert.equal(page.shown, 'fresh');
});
