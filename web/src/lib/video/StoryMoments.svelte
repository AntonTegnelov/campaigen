<script lang="ts">
	import { decideMoment, getMoments, searchMoments, videoFrameUrl } from '#lib/api/client.ts';
	import type { MomentBoard } from '#lib/api/generated/MomentBoard.ts';
	import type { StoryMoment } from '#lib/api/generated/StoryMoment.ts';
	import type { StoryVideo } from '#lib/api/generated/StoryVideo.ts';
	import { clock } from './format.ts';

	interface Props {
		organisationId: string;
		storyId: string;
		videos: StoryVideo[];
		/** Whether every video was looked at and transcribed. */
		ready: boolean;
	}

	let { organisationId, storyId, videos, ready }: Props = $props();

	/** Null until loaded. */
	let board = $state<MomentBoard | null>(null);
	let busy = $state(false);
	let error: string | null = $state(null);

	const worths = ['', 'Could be used', 'Shows a step', 'The story needs it'];

	/** Shows what `action` answers, or its error, unless another story is shown by then. */
	async function attempt(action: () => Promise<MomentBoard>) {
		const shown = storyId;
		busy = true;
		error = null;
		try {
			const answer = await action();
			if (shown === storyId) {
				board = answer;
			}
		} catch (cause) {
			if (shown === storyId) {
				error = cause instanceof Error ? cause.message : String(cause);
			}
		} finally {
			busy = false;
		}
	}

	function load() {
		void attempt(() => getMoments(organisationId, storyId));
	}

	/** Changes when the story is made from other videos, and so has other moments. */
	const madeFrom = $derived(videos.map((video) => video.id).join());

	$effect(() => {
		if (organisationId && storyId && madeFrom) {
			board = null;
			load();
		}
	});

	function search() {
		const anew = board?.state.kind === 'finished';
		if (!anew || confirm('Go through all of it again? The moments below are replaced.')) {
			void attempt(() => searchMoments(organisationId, storyId));
		}
	}

	function strike(moment: StoryMoment, struck: boolean) {
		void attempt(() => decideMoment(organisationId, moment.id, { struck }));
	}

	function nameOf(videoId: string): string {
		return videos.find((video) => video.id === videoId)?.name ?? '';
	}
</script>

<section>
	<h2>What happens in it</h2>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if board}
		<p class={board.state.kind === 'stopped' ? 'error' : 'muted'}>
			{#if board.state.kind === 'unread'}
				{ready
					? 'The footage can be gone through for moments that tell the story.'
					: 'Once every video was gone through, the moments that tell the story can be looked for.'}
			{:else if board.state.kind === 'working'}
				Looking for the moments that tell the story, {clock(board.read_ms)} of {clock(
					board.footage_ms
				)} seen
			{:else if board.state.kind === 'stopped'}
				Stopped after {clock(board.read_ms)}: {board.state.reason}
			{:else}
				All of it was seen{board.skipped_ms > 0
					? `, except ${clock(board.skipped_ms)} the language model declined to look at`
					: ''}. Strike out what is not to be used.
			{/if}
		</p>
		{#if board.state.kind === 'working'}
			<button type="button" disabled={busy} onclick={load}>Look again</button>
		{:else}
			<button type="button" disabled={busy || !ready} onclick={search}
				>{board.state.kind === 'finished'
					? 'Go through it again'
					: board.read_ms > 0
						? 'Go on'
						: 'Find the moments'}</button
			>
		{/if}
		<ul>
			{#each board.moments as moment (moment.id)}
				<li class:struck={moment.struck}>
					{#if moment.frame_at_ms !== null}
						<img
							src={videoFrameUrl(organisationId, moment.video_id, moment.frame_at_ms)}
							alt="{nameOf(moment.video_id)} at {clock(moment.frame_at_ms)}"
							loading="lazy"
						/>
					{/if}
					<div>
						<div class="muted">
							{nameOf(moment.video_id)}, {clock(moment.from_ms)} to {clock(moment.to_ms)}.
							{worths[moment.worth]}
						</div>
						<div class="what">{moment.what}</div>
						<button
							type="button"
							class="link"
							disabled={busy}
							onclick={() => {
								strike(moment, !moment.struck);
							}}>{moment.struck ? 'Use it after all' : 'Strike out'}</button
						>
					</div>
				</li>
			{:else}
				{#if board.state.kind === 'finished'}
					<li class="muted">Nothing in the footage shows the story.</li>
				{/if}
			{/each}
		</ul>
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
		display: flex;
		flex-wrap: wrap;
		gap: 0.75rem;
		border-top: 1px solid var(--border);
		padding: 0.75rem 0;
	}

	li > div {
		flex: 1 1 16rem;
	}

	img {
		width: 12rem;
		align-self: flex-start;
		border-radius: 0.25rem;
	}

	.struck img,
	.struck .what {
		opacity: 0.4;
	}

	.struck .what {
		text-decoration: line-through;
	}

	.error {
		color: var(--danger);
	}
</style>
