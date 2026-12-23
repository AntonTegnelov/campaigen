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
	const stillUrl = $derived(
		cut.still_at_ms === null ? null : cutStillUrl(organisationId, cut.id, cut.still_at_ms)
	);
</script>

{#snippet form(oncancel: (() => void) | null)}
	<ShortForm cropAt={short?.crop_at ?? null} {stillUrl} {wide} {busy} {onrender} {oncancel} />
{/snippet}

<div class="short">
	{#if !short}
		{@render form(null)}
	{:else if short.state.kind === 'working'}
		<p class="muted">The short is being rendered.</p>
		<button type="button" disabled={busy} onclick={onload}>Look again</button>
	{:else if short.state.kind === 'failed'}
		<p class="error">The short could not be rendered: {short.state.reason}</p>
		{@render form(null)}
	{:else}
		{@const { accepted, size_bytes } = short.state}
		<!-- The subtitles are part of the picture. -->
		<!-- svelte-ignore a11y_media_has_caption -->
		<video controls preload="metadata" src={shortUrl(organisationId, short.id)}></video>
		<div class="actions">
			{#if accepted}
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
				<button
					type="button"
					disabled={busy}
					onclick={() => {
						replacing = short.id;
					}}>Render another</button
				>
			{/if}
			<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
			<a href={shortUrl(organisationId, short.id)} download="{cut.title}.mp4"
				>Download, {(size_bytes / 1_000_000).toFixed(1)} MB</a
			>
		</div>
		{#if replacing === short.id && !accepted}
			<p class="muted">The new one takes this one's place.</p>
			{@render form(() => {
				replacing = null;
			})}
		{/if}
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
