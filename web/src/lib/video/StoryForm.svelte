<script lang="ts">
	import { untrack } from 'svelte';
	import type { Story } from '#lib/api/generated/Story.ts';
	import type { StoryInput } from '#lib/api/generated/StoryInput.ts';
	import type { VideoSource } from '#lib/api/generated/VideoSource.ts';
	import { nonBlank } from '#lib/text.ts';
	import { clock } from './format.ts';

	interface Props {
		/** Null for a new one. */
		story: Story | null;
		/** Every video it can be made from. */
		videos: VideoSource[];
		onsave: (input: StoryInput) => Promise<void>;
		oncancel: () => void;
	}

	let { story, videos, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => story);

	let title = $state(start?.title ?? '');
	let account = $state(start?.account ?? '');
	let seconds = $state((start?.length_ms ?? 60_000) / 1000);
	/** In the order they were ticked, also those that were forgotten since. */
	let ticked: string[] = $state(start?.videos.map((video) => video.id) ?? []);
	const chosen = $derived(ticked.filter((id) => videos.some((video) => video.id === id)));
	let error: string | null = $state(null);
	let saving = $state(false);

	function tick(id: string, on: boolean) {
		ticked = on ? [...chosen, id] : chosen.filter((other) => other !== id);
	}

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		error = null;
		try {
			await onsave({ title, account, length_ms: Math.round(seconds * 1000), video_ids: chosen });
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
	<label>
		What you did, and why
		<textarea bind:value={account} required rows="6" maxlength="20000"></textarea>
	</label>
	<label>
		Length in seconds, from 20 to 240
		<input type="number" bind:value={seconds} required min="20" max="240" />
	</label>
	<fieldset>
		<legend>Made from, in the order you tick them</legend>
		{#each videos as video (video.id)}
			{@const place = chosen.indexOf(video.id)}
			<label class="choice">
				<input
					type="checkbox"
					checked={place !== -1}
					onchange={(event) => {
						tick(video.id, event.currentTarget.checked);
					}}
				/>
				{place === -1 ? '' : `${String(place + 1)}. `}{video.name}
				<span class="muted">{video.brand}, {clock(video.duration_ms)}</span>
			</label>
		{/each}
	</fieldset>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving || chosen.length === 0}>Save</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
