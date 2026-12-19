/** A request to the server that answers with a fresh copy of the page's board. */
export type BoardAction<T> = (organisationId: string) => Promise<T>;

export interface BoardPage<T> {
	/** Reads the board as it stands. */
	read: BoardAction<T>;
	/** The organisation the page currently shows. */
	organisation: () => string;
	show: (board: T) => void;
	showError: (message: string | null) => void;
	setBusy: (busy: boolean) => void;
}

function message(cause: unknown): string {
	return cause instanceof Error ? cause.message : String(cause);
}

/**
 * The request pattern of a page that shows one board: every answer carries
 * the whole board, and only the newest request's answer is shown, so a slow
 * answer never overwrites a newer one.
 */
export class BoardRequests<T> {
	readonly #page: BoardPage<T>;
	#latest = 0;

	constructor(page: BoardPage<T>) {
		this.#page = page;
	}

	async #request(action: BoardAction<T>, isChange: boolean): Promise<void> {
		const number = ++this.#latest;
		const organisationId = this.#page.organisation();
		const next = await action(organisationId);
		if (organisationId !== this.#page.organisation()) {
			return;
		}
		if (number === this.#latest) {
			this.#page.show(next);
		} else if (isChange) {
			// A newer request may have been answered from a snapshot taken before
			// this change committed; read again so the page shows both.
			this.refresh();
		}
	}

	/** Reads the board again; a failure is shown as the page's error. */
	refresh(): void {
		this.#request(this.#page.read, false).catch((cause: unknown) => {
			this.#page.showError(message(cause));
		});
	}

	/** Runs a change; when it fails, shows the error beside the current state. */
	async change(action: BoardAction<T>): Promise<void> {
		this.#page.setBusy(true);
		this.#page.showError(null);
		try {
			await this.#request(action, true);
		} catch (cause) {
			this.#page.showError(message(cause));
			this.refresh();
		} finally {
			this.#page.setBusy(false);
		}
	}

	/**
	 * Saves through a form, which shows the error itself when saving fails.
	 * A failed save reads the board again: it may have overtaken a refresh
	 * whose answer is then dropped as no longer the newest.
	 */
	async save(action: BoardAction<T>): Promise<void> {
		try {
			await this.#request(action, true);
		} catch (cause) {
			this.refresh();
			throw cause;
		}
	}
}
