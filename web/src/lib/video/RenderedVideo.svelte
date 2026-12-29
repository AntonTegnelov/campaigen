<script lang="ts">
	import type { Snippet } from 'svelte';
	import { shortUrl } from '#lib/api/client.ts';
	import type { ShortRender } from '#lib/api/generated/ShortRender.ts';
	import type { VideoShort } from '#lib/api/generated/VideoShort.ts';

	interface Props {
		organisationId: string;
		/** What it is called, such as "short". */
		what: string;
		/** What a downloaded file is named. */
		title: string;
		/** The finished one. */
		video: VideoShort | null;
		/** The one that is being rendered, or could not be. */
		rendering: ShortRender | null;
		busy: boolean;
		onload: () => void;
		onaccept: (id: string, accepted: boolean) => void;
		/** Asks for a render; told how to close it when it can be. */
		form: Snippet<[(() => void) | null]>;
	}

	let { organisationId, what, title, video, rendering, busy, onload, onaccept, form }: Props =
		$props();

	/** The finished one a member wants another in place of. */
	let replacing: string | null = $state(null);

	const working = $derived(rendering !== null && rendering.failure === null);
</script>

<div class="render">
	{#if video}
		<!-- The subtitles are part of the picture. -->
		<!-- svelte-ignore a11y_media_has_caption -->
		<video controls preload="metadata" src={shortUrl(organisationId, video.id)}></video>
		<div class="actions">
			{#if video.accepted}
				<span class="accepted">Accepted</span>
				<button
					type="button"
					disabled={busy}
					onclick={() => {
						onaccept(video.id, false);
					}}>Take acceptance back</button
				>
			{:else}
				<button
					type="button"
					class="primary"
					disabled={busy}
					onclick={() => {
						onaccept(video.id, true);
					}}>Accept {what}</button
				>
				{#if !rendering}
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							replacing = video.id;
						}}>Render another</button
					>
				{/if}
			{/if}
			<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
			<a href={shortUrl(organisationId, video.id)} download="{title}.mp4"
				>Download, {(video.size_bytes / 1_000_000).toFixed(1)} MB</a
			>
		</div>
	{/if}
	{#if working}
		<p class="muted">
			{video
				? 'Another is being rendered, and will take the place of this one.'
				: `The ${what} is being rendered.`}
		</p>
		<button type="button" disabled={busy} onclick={onload}>Look again</button>
	{:else if rendering}
		<p class="error">
			{video ? 'Another' : `The ${what}`} could not be rendered: {rendering.failure}
		</p>
		{@render form(null)}
	{:else if !video}
		{@render form(null)}
	{:else if replacing === video.id && !video.accepted}
		<p class="muted">This one stays until the new one is finished.</p>
		{@render form(() => {
			replacing = null;
		})}
	{/if}
</div>

<style>
	.render {
		margin-top: 0.75rem;
	}

	video {
		display: block;
		max-height: 30rem;
		max-width: 100%;
		border-radius: 0.25rem;
		background: black;
	}

	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.5rem;
		margin-top: 0.5rem;
	}

	.accepted {
		font-weight: 600;
	}

	.error {
		color: var(--danger);
	}
</style>
