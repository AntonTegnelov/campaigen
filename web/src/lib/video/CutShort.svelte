<script lang="ts">
	import { cutStillUrl, shortUrl } from '#lib/api/client.ts';
	import type { ShortInput } from '#lib/api/generated/ShortInput.ts';
	import type { VideoCut } from '#lib/api/generated/VideoCut.ts';
	import ShortForm from './ShortForm.svelte';

	interface Props {
		organisationId: string;
		cut: VideoCut;
		/** Whether the picture is wider than an upright one. */
		wide: boolean;
		busy: boolean;
		onload: () => void;
		onrender: (input: ShortInput) => void;
		onaccept: (shortId: string, accepted: boolean) => void;
	}

	let { organisationId, cut, wide, busy, onload, onrender, onaccept }: Props = $props();

	/** The rendered short a member wants another in place of. */
	let replacing: string | null = $state(null);

	const short = $derived(cut.short);
	const rendering = $derived(cut.rendering);
	const working = $derived(rendering !== null && rendering.failure === null);
	const stillUrl = $derived(
		cut.still_at_ms === null ? null : cutStillUrl(organisationId, cut.id, cut.still_at_ms)
	);
</script>

{#snippet form(oncancel: (() => void) | null)}
	<ShortForm
		cropAt={(rendering ?? short)?.crop_at ?? null}
		{stillUrl}
		{wide}
		{busy}
		{onrender}
		{oncancel}
	/>
{/snippet}

<div class="short">
	{#if short}
		<!-- The subtitles are part of the picture. -->
		<!-- svelte-ignore a11y_media_has_caption -->
		<video controls preload="metadata" src={shortUrl(organisationId, short.id)}></video>
		<div class="actions">
			{#if short.accepted}
				<span class="accepted">Accepted</span>
				<button
					type="button"
					disabled={busy}
					onclick={() => {
						onaccept(short.id, false);
					}}>Take acceptance back</button
				>
			{:else}
				<button
					type="button"
					class="primary"
					disabled={busy}
					onclick={() => {
						onaccept(short.id, true);
					}}>Accept short</button
				>
				{#if !rendering}
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							replacing = short.id;
						}}>Render another</button
					>
				{/if}
			{/if}
			<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
			<a href={shortUrl(organisationId, short.id)} download="{cut.title}.mp4"
				>Download, {(short.size_bytes / 1_000_000).toFixed(1)} MB</a
			>
		</div>
	{/if}
	{#if working}
		<p class="muted">
			{short
				? 'Another is being rendered, and will take the place of this one.'
				: 'The short is being rendered.'}
		</p>
		<button type="button" disabled={busy} onclick={onload}>Look again</button>
	{:else if rendering}
		<p class="error">
			{short ? 'Another' : 'The short'} could not be rendered: {rendering.failure}
		</p>
		{@render form(null)}
	{:else if !short}
		{@render form(null)}
	{:else if replacing === short.id && !short.accepted}
		<p class="muted">This one stays until the new one is finished.</p>
		{@render form(() => {
			replacing = null;
		})}
	{/if}
</div>

<style>
	.short {
		margin-top: 0.75rem;
	}

	video {
		display: block;
		height: 30rem;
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
