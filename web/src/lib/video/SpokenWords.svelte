<script lang="ts">
	import type { GuideWord } from '#lib/api/generated/GuideWord.ts';

	interface Props {
		words: GuideWord[];
		/** The moment that is heard, from the start of the script; null when none is. */
		atMs: number | null;
	}

	let { words, atMs }: Props = $props();

	/** Said already, being said, or still to come. */
	function when(word: GuideWord): string {
		if (atMs === null || atMs < word.from_ms) {
			return '';
		}
		return atMs < word.to_ms ? 'now' : 'said';
	}
</script>

<div>
	{#each words as word, place (place)}
		<span class={when(word)}>{word.text}</span>
	{/each}
</div>

<style>
	div {
		display: flex;
		flex-wrap: wrap;
		gap: 0 0.25em;
	}

	.said {
		opacity: 0.6;
	}

	.now {
		background: var(--accent);
		color: var(--accent-text);
		border-radius: 0.25rem;
	}
</style>
