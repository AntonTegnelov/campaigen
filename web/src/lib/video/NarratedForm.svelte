<script lang="ts">
	import { untrack } from 'svelte';
	import type { NarratedInput } from '#lib/api/generated/NarratedInput.ts';
	import type { ShortRender } from '#lib/api/generated/ShortRender.ts';
	import type { VideoShort } from '#lib/api/generated/VideoShort.ts';

	interface Props {
		/** The one rendered before, whose choices are kept at first. */
		before: ShortRender | VideoShort | null;
		/** Whether the picture is wider than an upright one, and so cropped at its sides. */
		wide: boolean;
		/** Whether the video has sound of its own. */
		hasSound: boolean;
		busy: boolean;
		onrender: (input: NarratedInput) => void;
		oncancel: (() => void) | null;
	}

	let { before, wide, hasSound, busy, onrender, oncancel }: Props = $props();

	const start = untrack(() => before);

	let framing: NarratedInput['framing']['kind'] = $state(
		start?.wide ? 'wide' : start !== null && start.crop_at !== null ? 'cropped' : 'whole'
	);
	let at = $state(start?.crop_at ?? 500);
	let originalSound = $state(start?.original_sound ?? false);

	function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		onrender({
			framing: framing === 'cropped' ? { kind: framing, at } : { kind: framing },
			original_sound: originalSound
		});
	}
</script>

<form class="panel-form" {onsubmit}>
	<fieldset>
		<legend>Picture</legend>
		<label class="choice">
			<input type="radio" bind:group={framing} value="whole" />
			Upright, all of it over a blurred copy of itself
		</label>
		<label class="choice">
			<input type="radio" bind:group={framing} value="cropped" />
			Upright, cropped to fill the screen
		</label>
		{#if wide}
			<label class="choice">
				<input type="radio" bind:group={framing} value="wide" />
				Wide
			</label>
		{/if}
	</fieldset>
	{#if framing === 'cropped'}
		<label>
			What is kept, from {wide ? 'left to right' : 'top to bottom'}
			<input type="range" min="0" max="1000" step="10" bind:value={at} />
		</label>
	{/if}
	{#if hasSound}
		<label class="choice">
			<input type="checkbox" bind:checked={originalSound} />
			Keep the video's own sound low beneath the voice
		</label>
	{/if}
	<p class="muted">
		The take that is used is evened out, and its script is put in as subtitles. If the voice goes on
		longer than the part, the last picture stands still until it ends.
	</p>
	<div class="actions">
		<button type="submit" class="primary" disabled={busy}>Make the video</button>
		{#if oncancel}
			<button type="button" onclick={oncancel}>Cancel</button>
		{/if}
	</div>
</form>
