<script lang="ts">
	import type { GuideLine } from '#lib/api/generated/GuideLine.ts';
	import SpokenWords from './SpokenWords.svelte';

	interface Props {
		lines: GuideLine[];
		/** The moment that is heard, from the start of the script; null when none is. */
		atMs: number | null;
	}

	let { lines, atMs }: Props = $props();

	const seconds = new Intl.NumberFormat(undefined, {
		minimumFractionDigits: 1,
		maximumFractionDigits: 1
	});
</script>

<ol>
	{#each lines as line, index (index)}
		<li>
			<SpokenWords words={line.words} {atMs} />
			<span class="muted">{seconds.format((line.to_ms - line.from_ms) / 1000)} s</span>
		</li>
	{/each}
</ol>

<style>
	ol {
		list-style: none;
		margin: 0.5rem 0;
		padding-left: 0.75rem;
		border-left: 3px solid var(--border);
	}

	li {
		display: flex;
		gap: 0.75rem;
		align-items: baseline;
		padding: 0.125rem 0;
	}
</style>
