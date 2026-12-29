<script lang="ts">
	import { untrack } from 'svelte';
	import type { ShortInput } from '#lib/api/generated/ShortInput.ts';

	interface Props {
		/** Where the crop is at first, as in `ShortInput`. */
		cropAt: number | null;
		/** A picture of the cut to choose the crop on, if one was taken. */
		stillUrl: string | null;
		/** Whether the picture is wider than an upright one, and so cropped at its sides. */
		wide: boolean;
		busy: boolean;
		onrender: (input: ShortInput) => void;
		oncancel: (() => void) | null;
	}

	let { cropAt, stillUrl, wide, busy, onrender, oncancel }: Props = $props();

	let framing: 'whole' | 'cropped' = $state(untrack(() => (cropAt === null ? 'whole' : 'cropped')));
	let at = $state(untrack(() => cropAt ?? 500));

	function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		onrender({ crop_at: framing === 'cropped' ? at : null });
	}
</script>

<form class="panel-form" {onsubmit}>
	<fieldset>
		<legend>Picture</legend>
		<label class="choice">
			<input type="radio" bind:group={framing} value="whole" />
			All of it, over a blurred copy of itself
		</label>
		<label class="choice">
			<input type="radio" bind:group={framing} value="cropped" />
			Cropped to fill the screen
		</label>
	</fieldset>
	{#if framing === 'cropped'}
		{#if stillUrl}
			<div class="still">
				<img src={stillUrl} alt="" />
				<div class="kept" class:wide style:--at="{at / 10}%" style:--back="{-at / 10}%"></div>
			</div>
		{/if}
		<label>
			What is kept, from {wide ? 'left to right' : 'top to bottom'}
			<input type="range" min="0" max="1000" step="10" bind:value={at} />
		</label>
	{/if}
	<p class="muted">
		The words said are put in as subtitles. Rendering takes the computer that has the video a few
		minutes.
	</p>
	<div class="actions">
		<button type="submit" class="primary" disabled={busy}>Render short</button>
		{#if oncancel}
			<button type="button" onclick={oncancel}>Cancel</button>
		{/if}
	</div>
</form>

<style>
	.still {
		position: relative;
		overflow: hidden;
		width: fit-content;
		max-width: min(100%, 20rem);
	}

	img {
		display: block;
		max-width: 100%;
	}

	/* What is not kept is darkened by the shadow around what is. */
	.kept {
		position: absolute;
		aspect-ratio: 9 / 16;
		box-shadow: 0 0 0 100rem rgb(0 0 0 / 60%);
		width: 100%;
		top: var(--at);
		transform: translateY(var(--back));
	}

	.kept.wide {
		width: auto;
		height: 100%;
		top: 0;
		left: var(--at);
		transform: translateX(var(--back));
	}
</style>
