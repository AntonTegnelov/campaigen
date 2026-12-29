<script lang="ts">
	import { untrack } from 'svelte';
	import type { AcceptedVideo } from '#lib/api/generated/AcceptedVideo.ts';
	import type { Platform } from '#lib/api/generated/Platform.ts';
	import type { Release } from '#lib/api/generated/Release.ts';
	import type { ReleaseInput } from '#lib/api/generated/ReleaseInput.ts';
	import DueFields from '#lib/planning/DueFields.svelte';
	import { chosenDue, dueChoice, type DueChoice } from '#lib/planning/timing.ts';
	import { nonBlank } from '#lib/text.ts';
	import { platformNames, platforms } from './platforms.ts';

	interface Props {
		videos: AcceptedVideo[];
		/** The release being edited; absent when adding a new one. */
		release?: Release;
		onsave: (input: ReleaseInput) => Promise<void>;
		oncancel: () => void;
	}

	let { videos, release, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => release);

	let videoId = $state(start?.video?.id ?? '');
	let platform: Platform = $state(start?.platform ?? 'youtube');
	let title = $state(start?.title ?? '');
	let text = $state(start?.text ?? '');
	let due: DueChoice = $state(dueChoice(start?.due));
	let at = $state(start?.at ?? '');
	let strong = $state(start?.strong ?? false);
	let error: string | null = $state(null);
	let saving = $state(false);

	/** A video's own title is a start for the release's. */
	function onVideoChange() {
		if (title.trim() === '') {
			title = videos.find((video) => video.id === videoId)?.title ?? '';
		}
	}

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const chosen = chosenDue(due);
		if (chosen === null) {
			error = 'Enter when it is published.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({
				video_id: videoId,
				platform,
				title,
				text,
				due: chosen,
				at: at === '' ? null : at,
				strong
			});
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<div class="pair">
		<label>
			Video
			<select bind:value={videoId} onchange={onVideoChange} required>
				<option value="" disabled>Choose a finished video</option>
				{#each videos as video (video.id)}
					<option value={video.id}>{video.title} ({video.wide ? 'wide' : 'upright'})</option>
				{/each}
			</select>
		</label>
		<label>
			Platform
			<select bind:value={platform}>
				{#each platforms as choice (choice)}
					<option value={choice}>{platformNames[choice]}</option>
				{/each}
			</select>
		</label>
	</div>
	<label>
		Title
		<input bind:value={title} required maxlength="200" pattern={nonBlank} />
	</label>
	<label>
		Text with it
		<textarea bind:value={text} maxlength="2000" rows="3"></textarea>
	</label>
	<div class="pair">
		<DueFields label="Published" bind:choice={due} inCampaign />
		<label>
			Time, where you are
			<input type="time" bind:value={at} />
		</label>
	</div>
	<label class="choice">
		<input type="checkbox" bind:checked={strong} />
		One of the strongest: a proposed schedule opens and closes with these
	</label>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}
			>{release ? 'Save' : 'Add release'}</button
		>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>

<style>
	.error {
		color: var(--danger);
	}
</style>
