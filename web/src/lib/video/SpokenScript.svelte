<script lang="ts">
	import type { GuideLine } from '#lib/api/generated/GuideLine.ts';

	interface Props {
		lines: GuideLine[];
		/** The moment that is heard, from the start of the script; null when none is. */
		atMs: number | null;
	}

	let { lines, atMs }: Props = $props();

	/** Said already, being said, or still to come. */
	function when(fromMs: number, toMs: number): string {
		if (atMs === null || atMs < fromMs) {
			return '';
		}
		return atMs < toMs ? 'now' : 'said';
	}

	const seconds = new Intl.NumberFormat(undefined, {
		minimumFractionDigits: 1,
		maximumFractionDigits: 1
	});
</script>

<ol>
	{#each lines as line, index (index)}
		<li>
			<div class="words">
				{#each line.words as word, place (place)}
					<span class={when(word.from_ms, word.to_ms)}>{word.text}</span>
				{/each}
			</div>
			<span class="muted">{seconds.format((line.to_ms - line.from_ms) / 1000)} s</span>
		</li>
	{/each}
</ol>

<style>
	.words {
		display: flex;
		flex-wrap: wrap;
		gap: 0 0.25em;
	}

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

	.said {
		color: var(--muted);
	}

	.now {
		background: var(--accent);
		color: var(--accent-text);
		border-radius: 0.25rem;
	}
</style>
