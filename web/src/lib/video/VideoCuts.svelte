<script lang="ts">
	import {
		acceptShort,
		askForStills,
		cutStillUrl,
		decideCut,
		getCuts,
		renderShort,
		searchCuts,
		updateCut
	} from '#lib/api/client.ts';
	import type { CutBoard } from '#lib/api/generated/CutBoard.ts';
	import type { CutInput } from '#lib/api/generated/CutInput.ts';
	import type { CutStatus } from '#lib/api/generated/CutStatus.ts';
	import type { ShortInput } from '#lib/api/generated/ShortInput.ts';
	import type { TranscriptLine } from '#lib/api/generated/TranscriptLine.ts';
	import type { VideoCut } from '#lib/api/generated/VideoCut.ts';
	import CutForm from './CutForm.svelte';
	import CutShort from './CutShort.svelte';
	import CutWords from './CutWords.svelte';
	import { clock } from './format.ts';

	interface Props {
		organisationId: string;
		videoId: string;
		durationMs: number;
		/** Whether the picture is wider than an upright one. */
		wide: boolean;
		/** Told of each line of the transcript that was corrected; null when it was deleted. */
		oncorrected: (line: TranscriptLine, corrected: TranscriptLine | null) => void;
	}

	let { organisationId, videoId, durationMs, wide, oncorrected }: Props = $props();

	let board = $state<CutBoard | null>(null);
	let editing: string | null = $state(null);
	let correcting: string | null = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);

	const working = $derived(board?.search?.state.kind === 'working');
	const declined = $derived(board?.cuts.filter((cut) => cut.status === 'declined') ?? []);
	const kept = $derived(board?.cuts.filter((cut) => cut.status !== 'declined') ?? []);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	/** Shows what `action` answers, or its error, unless another video is shown by then. */
	async function attempt(action: (organisationId: string) => Promise<CutBoard>) {
		const shown = videoId;
		busy = true;
		error = null;
		try {
			const answer = await action(organisationId);
			if (shown === videoId) {
				board = answer;
			}
		} catch (cause) {
			if (shown === videoId) {
				error = message(cause);
			}
		} finally {
			busy = false;
		}
	}

	function load() {
		void attempt((organisation) => getCuts(organisation, videoId));
	}

	$effect(() => {
		if (organisationId && videoId) {
			board = null;
			editing = null;
			correcting = null;
			load();
		}
	});

	function decide(cut: VideoCut, status: CutStatus) {
		void attempt((organisation) => decideCut(organisation, cut.id, { status }));
	}

	/** Saves through the form, which shows the error if saving fails. */
	async function save(cut: VideoCut, input: CutInput) {
		const shown = videoId;
		const answer = await updateCut(organisationId, cut.id, input);
		if (shown === videoId) {
			board = answer;
			editing = null;
		}
	}
</script>

{#snippet described(cut: VideoCut)}
	<div>
		<strong>{cut.title}</strong>
		<span class="muted"
			>{clock(cut.from_ms)} to {clock(cut.to_ms)}, {Math.round((cut.to_ms - cut.from_ms) / 1000)} seconds</span
		>
		{#if cut.status === 'approved'}
			<span class="approved">Approved</span>
		{/if}
	</div>
{/snippet}

<section>
	<h2>Shorts</h2>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if board}
		<p class={board.search?.state.kind === 'stopped' ? 'error' : 'muted'}>
			{#if !board.search}
				The transcript can be read for moments that work as shorts by themselves.
			{:else if board.search.state.kind === 'working'}
				Looking for moments, {clock(board.search.done_ms)} of {clock(durationMs)} read
			{:else if board.search.state.kind === 'stopped'}
				Looking for moments stopped at {clock(board.search.done_ms)}: {board.search.state.reason}
			{:else}
				The whole transcript was read{board.search.skipped_ms > 0
					? `, except ${clock(board.search.skipped_ms)} the language model declined to read`
					: ''}.
			{/if}
		</p>
		{#if working}
			<button type="button" disabled={busy} onclick={load}>Look again</button>
		{:else}
			<button
				type="button"
				disabled={busy}
				onclick={() => {
					void attempt((organisation) => searchCuts(organisation, videoId));
				}}
				>{board.search?.state.kind === 'stopped'
					? 'Go on'
					: board.search
						? 'Look for more'
						: 'Find moments'}</button
			>
		{/if}
		{#if board.stills_failure}
			<p class="error">
				Pictures of the moments could not be taken: {board.stills_failure}
				<button
					type="button"
					class="link"
					disabled={busy}
					onclick={() => {
						void attempt((organisation) => askForStills(organisation, videoId));
					}}>Try again</button
				>
			</p>
		{/if}
		<ul>
			{#each kept as cut (cut.id)}
				<li>
					{@render described(cut)}
					{#if cut.still_at_ms !== null}
						<img
							src={cutStillUrl(organisationId, cut.id, cut.still_at_ms)}
							alt="The video at {clock(cut.still_at_ms)}"
						/>
					{/if}
					<div class="muted">{cut.why}</div>
					{#if correcting === cut.id}
						<CutWords
							{organisationId}
							{videoId}
							cutId={cut.id}
							{oncorrected}
							onclose={() => {
								if (correcting === cut.id) {
									correcting = null;
								}
								load();
							}}
						/>
					{:else}
						<blockquote>
							{cut.text}
							<button
								type="button"
								class="link"
								onclick={() => {
									correcting = cut.id;
								}}>Correct words</button
							>
						</blockquote>
					{/if}
					{#if editing === cut.id}
						<CutForm
							{cut}
							onsave={(input: CutInput) => save(cut, input)}
							oncancel={() => {
								editing = null;
							}}
						/>
					{:else}
						<div class="actions">
							{#if cut.status === 'approved'}
								<button
									type="button"
									disabled={busy}
									onclick={() => {
										decide(cut, 'proposed');
									}}>Take back</button
								>
							{:else}
								<button
									type="button"
									class="primary"
									disabled={busy}
									onclick={() => {
										decide(cut, 'approved');
									}}>Approve</button
								>
								<button
									type="button"
									disabled={busy}
									onclick={() => {
										editing = cut.id;
									}}>Adjust</button
								>
								<button
									type="button"
									disabled={busy}
									onclick={() => {
										decide(cut, 'declined');
									}}>Decline</button
								>
							{/if}
						</div>
						{#if cut.status === 'approved'}
							<CutShort
								{organisationId}
								{cut}
								{wide}
								{busy}
								onload={load}
								onrender={(input: ShortInput) => {
									void attempt((organisation) => renderShort(organisation, cut.id, input));
								}}
								onaccept={(shortId: string, accepted: boolean) => {
									void attempt((organisation) => acceptShort(organisation, shortId, { accepted }));
								}}
							/>
						{/if}
					{/if}
				</li>
			{:else}
				{#if board.search && !working}
					<li class="muted">No moments are proposed.</li>
				{/if}
			{/each}
		</ul>
		{#if declined.length > 0}
			<details>
				<summary>Declined ({declined.length})</summary>
				<ul>
					{#each declined as cut (cut.id)}
						<li>
							{@render described(cut)}
							<button
								type="button"
								class="link"
								disabled={busy}
								onclick={() => {
									decide(cut, 'proposed');
								}}>Take back</button
							>
						</li>
					{/each}
				</ul>
			</details>
		{/if}
	{/if}
</section>

<style>
	section {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 1rem;
		margin-bottom: 1.5rem;
	}

	h2 {
		margin: 0;
		font-size: 1.25rem;
	}

	ul {
		list-style: none;
		margin: 0.75rem 0 0;
		padding: 0;
	}

	li {
		border-top: 1px solid var(--border);
		padding: 0.75rem 0;
	}

	img {
		display: block;
		max-width: min(100%, 20rem);
		max-height: 20rem;
		margin: 0.5rem 0;
		border-radius: 0.25rem;
	}

	blockquote {
		margin: 0.5rem 0;
		padding-left: 0.75rem;
		border-left: 3px solid var(--border);
	}

	.actions {
		display: flex;
		gap: 0.5rem;
	}

	.approved {
		font-weight: 600;
	}

	.error {
		color: var(--danger);
	}
</style>
