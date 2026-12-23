<script lang="ts">
	import { onMount } from 'svelte';
	import { correctLine, getCutLines } from '#lib/api/client.ts';
	import type { TranscriptLine } from '#lib/api/generated/TranscriptLine.ts';
	import { clock } from './format.ts';

	interface Props {
		organisationId: string;
		videoId: string;
		cutId: string;
		/** Told of each line that was corrected, and what it is now; null when it was deleted. */
		oncorrected: (line: TranscriptLine, corrected: TranscriptLine | null) => void;
		onclose: () => void;
	}

	let { organisationId, videoId, cutId, oncorrected, onclose }: Props = $props();

	/** Null until loaded. */
	let lines = $state<{ line: TranscriptLine; typed: string }[] | null>(null);
	let error: string | null = $state(null);
	let saving = $state(false);

	const changed = $derived(lines?.filter(({ line, typed }) => typed.trim() !== line.text) ?? []);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	onMount(async () => {
		try {
			const loaded = await getCutLines(organisationId, cutId);
			lines = loaded.map((line) => ({ line, typed: line.text }));
		} catch (cause) {
			error = message(cause);
		}
	});

	/** Saves the lines that were changed, one by one; those before one that fails stay saved. */
	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		error = null;
		try {
			for (const entry of changed) {
				const { from_ms, position } = entry.line;
				const text = entry.typed.trim();
				const was = entry.line.text;
				const corrected = await correctLine(organisationId, videoId, {
					from_ms,
					position,
					was,
					text
				});
				oncorrected(entry.line, corrected);
				entry.line = { ...entry.line, text: corrected?.text ?? '' };
				entry.typed = entry.line.text;
			}
			onclose();
		} catch (cause) {
			error = message(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	{#each lines ?? [] as entry (`${String(entry.line.from_ms)}-${String(entry.line.position)}`)}
		<label>
			{clock(entry.line.from_ms)}
			<input bind:value={entry.typed} />
		</label>
	{/each}
	<p class="muted">
		Write what is said. The subtitles of the next render show it, at the times it was heard. Leave a
		line empty if nobody says anything there.
	</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving || changed.length === 0}
			>Save words</button
		>
		<button type="button" onclick={onclose}>Cancel</button>
	</div>
</form>

<style>
	.error {
		color: var(--danger);
	}
</style>
