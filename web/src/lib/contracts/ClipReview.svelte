<script lang="ts">
	import { clipFrameUrl, clipVideoUrl } from '#lib/api/client.ts';
	import type { ClipFinding } from '#lib/api/generated/ClipFinding.ts';
	import type { EvidenceClip } from '#lib/api/generated/EvidenceClip.ts';
	import type { FindingChoice } from '#lib/api/generated/FindingChoice.ts';
	import type { Verdict } from '#lib/api/generated/Verdict.ts';
	import { clock } from '#lib/video/format.ts';

	interface Props {
		organisationId: string;
		/** A kept clip. */
		clip: EvidenceClip;
		busy: boolean;
		oncheck: () => void;
		onload: () => void;
		ondecide: (finding: ClipFinding, status: FindingChoice) => void;
	}

	let { organisationId, clip, busy, oncheck, onload, ondecide }: Props = $props();

	const check = $derived(clip.check);
	const working = $derived(check?.state.kind === 'watching' || check?.state.kind === 'comparing');

	const verdicts: Record<Verdict, string> = {
		met: 'Met',
		not_seen: 'Not seen',
		unclear: 'Unclear'
	};
</script>

{#if check}
	<p class={check.state.kind === 'stopped' ? 'error' : 'muted'}>
		{#if check.state.kind === 'watching'}
			One of your computers is going through the clip.
		{:else if check.state.kind === 'comparing'}
			The clip is being compared with the contract's terms.
		{:else if check.state.kind === 'stopped'}
			Checking stopped: {check.state.reason}
		{:else}
			Checked against the contract's terms{check.skipped_ms > 0
				? `, except ${clock(check.skipped_ms)} the language model declined to look at`
				: ''}.
			{#if check.findings.length === 0}
				Nothing in them is something a clip can show.
			{/if}
		{/if}
	</p>
{/if}
{#if working}
	<button type="button" disabled={busy} onclick={onload}>Look again</button>
{:else}
	<button type="button" disabled={busy} onclick={oncheck}
		>{check?.state.kind === 'stopped'
			? 'Go on'
			: check
				? 'Check again'
				: 'Check against the terms'}</button
	>
{/if}
{#if check && check.findings.length > 0}
	<ul>
		{#each check.findings as finding (finding.id)}
			<li class:dismissed={finding.status === 'dismissed'}>
				<div><strong>{finding.term}</strong>: {verdicts[finding.verdict]}</div>
				<div>{finding.why}</div>
				{#each finding.moments as moment, place (place)}
					<figure>
						{#if moment.frame_at_ms !== null}
							<img
								src={clipFrameUrl(organisationId, clip.id, moment.frame_at_ms)}
								alt="The clip at {clock(moment.frame_at_ms)}"
								loading="lazy"
							/>
						{/if}
						<figcaption>
							<!-- eslint-disable svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
							<a
								href={`${clipVideoUrl(organisationId, clip.id)}#t=${String(Math.floor(moment.at_ms / 1000))}`}
								>{clock(moment.at_ms)}</a
							>
							<!-- eslint-enable svelte/no-navigation-without-resolve -->
							{moment.what}
						</figcaption>
					</figure>
				{/each}
				{#if finding.status === 'confirmed'}
					<span class="muted">Confirmed, and in the deliverable's evidence</span>
				{:else}
					<div class="actions">
						<button
							type="button"
							class="primary"
							disabled={busy}
							onclick={() => {
								ondecide(finding, 'confirmed');
							}}>Confirm</button
						>
						{#if finding.status === 'dismissed'}
							<span class="muted">Dismissed</span>
						{:else}
							<button
								type="button"
								disabled={busy}
								onclick={() => {
									ondecide(finding, 'dismissed');
								}}>Dismiss</button
							>
						{/if}
					</div>
				{/if}
			</li>
		{/each}
	</ul>
{/if}

<style>
	p {
		margin: 0.25rem 0;
	}

	ul {
		list-style: none;
		margin: 0.5rem 0;
		padding: 0;
	}

	li {
		border-top: 1px solid var(--border);
		padding: 0.5rem 0;
	}

	.dismissed > div:not(.actions),
	.dismissed > figure {
		opacity: 0.6;
	}

	figure {
		margin: 0.5rem 0;
	}

	img {
		display: block;
		max-width: min(100%, 20rem);
		border-radius: 0.25rem;
	}

	.actions {
		display: flex;
		align-items: center;
		gap: 0.5rem;
	}

	.error {
		color: var(--danger);
	}
</style>
