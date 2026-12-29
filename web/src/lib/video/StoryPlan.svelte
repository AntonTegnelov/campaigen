<script lang="ts">
	import { resolve } from '$app/paths';
	import {
		acceptFilm,
		addPart,
		deletePart,
		getPlan,
		graphicUrl,
		planStory,
		renderFilm,
		reorderParts,
		updatePart,
		videoFrameUrl
	} from '#lib/api/client.ts';
	import type { PartContent } from '#lib/api/generated/PartContent.ts';
	import type { PartInput } from '#lib/api/generated/PartInput.ts';
	import type { PlanBoard } from '#lib/api/generated/PlanBoard.ts';
	import type { StoryPart } from '#lib/api/generated/StoryPart.ts';
	import type { StoryVideo } from '#lib/api/generated/StoryVideo.ts';
	import PartForm from './PartForm.svelte';
	import RenderedVideo from './RenderedVideo.svelte';
	import { clock } from './format.ts';

	interface Props {
		organisationId: string;
		storyId: string;
		title: string;
		videos: StoryVideo[];
	}

	let { organisationId, storyId, title, videos }: Props = $props();

	/** Null until loaded. */
	let board = $state<PlanBoard | null>(null);
	/** The part whose form is open, or what a new one shows at first. */
	let editing: { id: string } | { content: PartContent } | null = $state.raw(null);
	let comment = $state('');
	let busy = $state(false);
	/** The shape of the film that is asked for. */
	let shape: 'upright' | 'wide' = $state('upright');
	let error: string | null = $state(null);

	const seconds = new Intl.NumberFormat(undefined, {
		minimumFractionDigits: 1,
		maximumFractionDigits: 1
	});

	/** Shows what `action` answers, or its error, unless another story is shown by then. */
	async function attempt(action: () => Promise<PlanBoard>) {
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
		void attempt(() => getPlan(organisationId, storyId));
	}

	/** Changes when the story is made from other videos, whose parts go with them. */
	const madeFrom = $derived(videos.map((video) => video.id).join());

	$effect(() => {
		if (organisationId && storyId && madeFrom) {
			board = null;
			editing = null;
			load();
		}
	});

	function plan(event: SubmitEvent) {
		event.preventDefault();
		void attempt(async () => {
			const answer = await planStory(organisationId, storyId, { comment });
			comment = '';
			return answer;
		});
	}

	/** Saves through the form, which shows the error if saving fails. */
	async function save(input: PartInput, id: string | null) {
		board =
			id === null
				? await addPart(organisationId, storyId, input)
				: await updatePart(organisationId, id, input);
		editing = null;
	}

	/** Moves the part at `place` by one towards the start or the end. */
	function move(place: number, by: -1 | 1) {
		const ids = board?.parts.map((part) => part.id) ?? [];
		[ids[place], ids[place + by]] = [ids[place + by], ids[place]];
		void attempt(() => reorderParts(organisationId, storyId, { part_ids: ids }));
	}

	function remove(part: StoryPart) {
		void attempt(() => deletePart(organisationId, part.id));
	}

	function stopEditing() {
		editing = null;
	}

	function describe(content: PartContent): string {
		if (content.kind === 'graphic') {
			return `Graphic: ${content.graphic.title}`;
		}
		const name = videos.find((video) => video.id === content.video_id)?.name ?? '';
		const speed = content.speed === 1 ? '' : `, ${String(content.speed)} times faster`;
		return `${name}, ${clock(content.from_ms)} to ${clock(content.to_ms)}${speed}`;
	}
</script>

<section>
	<h2>The plan</h2>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if board}
		{#if board.state.kind === 'working'}
			<p class="muted">A plan is being made from the moments that are not struck out.</p>
			<button type="button" disabled={busy} onclick={load}>Look again</button>
		{:else}
			{#if board.state.kind === 'stopped'}
				<p class="error">No plan was made: {board.state.reason}</p>
			{/if}
			<form onsubmit={plan}>
				{#if board.parts.length > 0}
					<label>
						What should be different
						<input bind:value={comment} maxlength="2000" />
					</label>
				{/if}
				<button type="submit" disabled={busy}
					>{board.parts.length > 0 ? 'Plan it anew' : 'Plan the story'}</button
				>
			</form>
			{#if board.parts.length > 0}
				<p class="muted">
					{clock(board.shown_ms)} in all, and {clock(board.length_ms)} was asked for. Parts you changed
					stay when it is planned anew.
				</p>
			{/if}
		{/if}
		<ol>
			{#each board.parts as part, place (part.id)}
				<li>
					{#if editing && 'id' in editing && editing.id === part.id}
						<PartForm
							{organisationId}
							content={part.content}
							line={part.line}
							{videos}
							onsave={(input: PartInput) => save(input, part.id)}
							oncancel={stopEditing}
						/>
					{:else}
						<div class="row">
							{#if part.content.kind === 'footage' && part.frame_at_ms !== null}
								<img
									src={videoFrameUrl(organisationId, part.content.video_id, part.frame_at_ms)}
									alt=""
									loading="lazy"
								/>
							{:else if part.content.kind === 'graphic'}
								<img
									src={graphicUrl(organisationId, part.content.graphic)}
									alt="How the graphic will look"
									loading="lazy"
								/>
							{/if}
							<div class="details">
								<div class="muted">
									{place + 1}. {describe(part.content)}. Shown for {seconds.format(
										part.shown_ms / 1000
									)} s{part.edited ? ', changed by you' : ''}
								</div>
								{#if part.line}
									<div>{part.line}</div>
								{/if}
								{#if part.line_ms > part.shown_ms}
									<div class="error">
										The line takes about {seconds.format(part.line_ms / 1000)} s to say, longer than the
										part is shown
									</div>
								{/if}
								<div class="actions">
									<button
										type="button"
										class="link"
										disabled={busy || place === 0}
										onclick={() => {
											move(place, -1);
										}}>Earlier</button
									>
									<button
										type="button"
										class="link"
										disabled={busy || place === board.parts.length - 1}
										onclick={() => {
											move(place, 1);
										}}>Later</button
									>
									<button
										type="button"
										class="link"
										disabled={busy}
										onclick={() => {
											editing = { id: part.id };
										}}>Edit</button
									>
									<button
										type="button"
										class="link"
										disabled={busy}
										onclick={() => {
											remove(part);
										}}>Remove</button
									>
								</div>
							</div>
						</div>
					{/if}
				</li>
			{/each}
		</ol>
		{#if editing && 'content' in editing}
			<PartForm
				{organisationId}
				content={editing.content}
				line=""
				{videos}
				onsave={(input: PartInput) => save(input, null)}
				oncancel={stopEditing}
			/>
		{:else}
			<div class="actions">
				<button
					type="button"
					disabled={videos.length === 0}
					onclick={() => {
						editing = {
							content: {
								kind: 'footage',
								video_id: videos[0].id,
								from_ms: 0,
								to_ms: Math.min(videos[0].duration_ms, 3000),
								speed: 1
							}
						};
					}}>Add footage</button
				>
				<button
					type="button"
					onclick={() => {
						editing = {
							content: {
								kind: 'graphic',
								graphic: { kind: 'title', title: '', subtitle: '' },
								duration_ms: 3000
							}
						};
					}}>Add a graphic</button
				>
			</div>
		{/if}
		{@const hasParts = board.parts.length > 0}
		{#if hasParts || board.video}
			<h3>The film</h3>
			<RenderedVideo
				{organisationId}
				what="film"
				{title}
				video={board.video}
				rendering={board.rendering}
				{busy}
				onload={load}
				onaccept={(id: string, accepted: boolean) => {
					void attempt(() => acceptFilm(organisationId, id, { accepted }));
				}}
			>
				{#snippet form(oncancel: (() => void) | null)}
					{#if hasParts}
						<form
							class="panel-form"
							onsubmit={(event) => {
								event.preventDefault();
								void attempt(() => renderFilm(organisationId, storyId, { wide: shape === 'wide' }));
							}}
						>
							<fieldset>
								<legend>Picture</legend>
								<label class="choice">
									<input type="radio" bind:group={shape} value="upright" />
									Upright, footage over a blurred copy of itself
								</label>
								<label class="choice">
									<input type="radio" bind:group={shape} value="wide" />
									Wide
								</label>
							</fieldset>
							<p class="muted">
								The lines are put in as captions. Footage is heard where it runs as it was filmed.
								Rendering takes the computer that has the videos some minutes, and longer where
								hours are shown in seconds.
							</p>
							<div class="actions">
								<button type="submit" class="primary" disabled={busy}>Render the film</button>
								{#if oncancel}
									<button type="button" onclick={oncancel}>Cancel</button>
								{/if}
							</div>
						</form>
					{/if}
				{/snippet}
			</RenderedVideo>
		{/if}
		{#if board.film_id}
			<p>
				<a
					href={resolve('/o/[organisation]/videos/[video]', {
						organisation: organisationId,
						video: board.film_id
					})}>Narrate it</a
				>
				<span class="muted">
					as a video of its own, without the captions and with its lines as the script
				</span>
			</p>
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
		margin: 0 0 0.5rem;
		font-size: 1.25rem;
	}

	section > form {
		display: flex;
		flex-wrap: wrap;
		gap: 0.75rem;
		align-items: end;
	}

	section > form label {
		flex: 1 1 16rem;
	}

	section > form input {
		box-sizing: border-box;
		width: 100%;
	}

	h3 {
		margin: 1rem 0 0;
		font-size: 1rem;
	}

	ol {
		list-style: none;
		margin: 0.75rem 0;
		padding: 0;
	}

	li {
		border-top: 1px solid var(--border);
		padding: 0.75rem 0;
	}

	.row {
		display: flex;
		flex-wrap: wrap;
		gap: 0.75rem;
	}

	.details {
		flex: 1 1 16rem;
	}

	img {
		width: 12rem;
		align-self: flex-start;
		border-radius: 0.25rem;
	}

	.actions {
		display: flex;
		gap: 0.75rem;
		margin-top: 0.25rem;
	}

	.error {
		color: var(--danger);
	}
</style>
