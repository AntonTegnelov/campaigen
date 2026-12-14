import type { Action } from 'svelte/action';

const MS_PER_DAY = 86_400_000;

/** Days since 1970-01-01 for an ISO calendar date, ignoring time zones. */
export function dayNumber(isoDate: string): number {
	const [year, month, day] = isoDate.split('-').map(Number);
	return Date.UTC(year, month - 1, day) / MS_PER_DAY;
}

/** The day number of today in the user's own time zone. */
export function today(): number {
	const now = new Date();
	return Date.UTC(now.getFullYear(), now.getMonth(), now.getDate()) / MS_PER_DAY;
}

/** The ISO calendar date of a day number. */
export function isoDate(day: number): string {
	return new Date(day * MS_PER_DAY).toISOString().slice(0, 10);
}

export function addDays(date: string, days: number): string {
	return isoDate(dayNumber(date) + days);
}

export interface DragByDaysOptions {
	/** Width of one day in pixels. */
	dayWidth: number;
	/** Pinned items do not move. */
	enabled: boolean;
	/** Called with the number of days the item was moved, never zero. */
	onmove: (days: number) => void;
}

/**
 * Lets an element be dragged sideways in whole days, or moved a day at a
 * time with the arrow keys while something in it has focus. The element
 * follows the pointer while dragging; where it ends up is for `onmove` to
 * decide. Buttons inside the element keep their own clicks and keys.
 */
export const dragByDays: Action<HTMLElement, DragByDaysOptions> = (node, initial) => {
	let options = initial;
	let startX: number | null = null;
	let days = 0;

	function fromButton(event: Event): boolean {
		return event.target instanceof Element && event.target.closest('button') !== null;
	}

	function onpointerdown(event: PointerEvent) {
		if (!options.enabled || event.button !== 0 || fromButton(event)) {
			return;
		}
		startX = event.clientX;
		days = 0;
		node.setPointerCapture(event.pointerId);
		node.classList.add('dragging');
	}

	function onpointermove(event: PointerEvent) {
		if (startX === null) {
			return;
		}
		days = Math.round((event.clientX - startX) / options.dayWidth);
		node.style.translate = `${String(days * options.dayWidth)}px 0`;
	}

	/** Ends a drag, returning how many days it moved the element. */
	function endDrag(): number {
		startX = null;
		node.style.translate = '';
		node.classList.remove('dragging');
		return days;
	}

	function onpointerup() {
		if (startX === null) {
			return;
		}
		const moved = endDrag();
		if (moved !== 0) {
			options.onmove(moved);
		}
	}

	function onpointercancel() {
		if (startX !== null) {
			endDrag();
		}
	}

	function onkeydown(event: KeyboardEvent) {
		if ((event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') || fromButton(event)) {
			return;
		}
		// The arrows belong to the item even while it cannot move, rather
		// than scrolling the calendar.
		event.preventDefault();
		if (options.enabled) {
			options.onmove(event.key === 'ArrowLeft' ? -1 : 1);
		}
	}

	node.addEventListener('pointerdown', onpointerdown);
	node.addEventListener('pointermove', onpointermove);
	node.addEventListener('pointerup', onpointerup);
	node.addEventListener('pointercancel', onpointercancel);
	node.addEventListener('keydown', onkeydown);
	return {
		update(next: DragByDaysOptions) {
			options = next;
		},
		destroy() {
			node.removeEventListener('pointerdown', onpointerdown);
			node.removeEventListener('pointermove', onpointermove);
			node.removeEventListener('pointerup', onpointerup);
			node.removeEventListener('pointercancel', onpointercancel);
			node.removeEventListener('keydown', onkeydown);
		}
	};
};
