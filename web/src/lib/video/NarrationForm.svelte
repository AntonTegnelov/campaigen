<script lang="ts">
	import { untrack } from 'svelte';
	import type { Narration } from '#lib/api/generated/Narration.ts';
	import type { NarrationInput } from '#lib/api/generated/NarrationInput.ts';
	import { nonBlank } from '#lib/text.ts';
	import { moment, parseMoment } from './format.ts';

	interface Props {
		/** Null for a new one. */
		narration: Narration | null;
		/** The length of the video. */
		durationMs: number;
		onsave: (input: NarrationInput) => Promise<void>;
		oncancel: () => void;
	}

	let { narration, durationMs, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(
		() => narration ?? { title: '', from_ms: 0, to_ms: Math.min(durationMs, 60_000), lines: [] }
	);

	let title = $state(start.title);
	let from = $state(moment(start.from_ms));
	let to = $state(moment(start.to_ms));
	let script = $state(start.lines.map((line) => line.text).join('\n'));
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		// The fields show tenths of a second; an end nobody touched is sent as it is.
		const fromMs = from === moment(start.from_ms) ? start.from_ms : parseMoment(from);
		const toMs = to === moment(start.to_ms) ? start.to_ms : parseMoment(to);
		if (fromMs === null || toMs === null) {
			error = 'Write a moment as minutes and seconds, such as 12:03.5, or with hours first.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({ title, from_ms: fromMs, to_ms: toMs, script });
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<label>
		Title
		<input bind:value={title} required maxlength="200" pattern={nonBlank} />
	</label>
	<div class="pair">
		<label>
			Over the video from
			<input bind:value={from} required />
		</label>
		<label>
			To
			<input bind:value={to} required />
		</label>
	</div>
	<label>
		Script, one line per thought
		<textarea bind:value={script} required rows="8" maxlength="20000"></textarea>
	</label>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>Save</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
