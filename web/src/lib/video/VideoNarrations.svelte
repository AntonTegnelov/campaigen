<script lang="ts">
	import {
		acceptNarratedVideo,
		addNarration,
		addTake,
		askForGuide,
		askForPreview,
		chooseTake,
		deleteNarration,
		deleteTake,
		getNarrations,
		makeNarratedVideo,
		updateNarration,
		type RecordedTake
	} from '#lib/api/client.ts';
	import type { NarratedInput } from '#lib/api/generated/NarratedInput.ts';
	import type { Narration } from '#lib/api/generated/Narration.ts';
	import type { NarrationInput } from '#lib/api/generated/NarrationInput.ts';
	import type { NarrationTake } from '#lib/api/generated/NarrationTake.ts';
	import { clock } from './format.ts';
	import NarratedForm from './NarratedForm.svelte';
	import NarrationForm from './NarrationForm.svelte';
	import NarrationGuide from './NarrationGuide.svelte';
	import NarrationRecorder from './NarrationRecorder.svelte';
	import RenderedVideo from './RenderedVideo.svelte';

	interface Props {
		organisationId: string;
		videoId: string;
		durationMs: number;
		/** Whether the picture is wider than an upright one. */
		wide: boolean;
		hasSound: boolean;
	}

	let { organisationId, videoId, durationMs, wide, hasSound }: Props = $props();

	/** Null until loaded. */
	let narrations = $state<Narration[] | null>(null);
	/** The narration whose form is open, or 'new'. */
	let editing: string | null = $state(null);
	let busy = $state(false);
	/** The narration with a recording that is not saved yet, which has to stay on the page. */
	let holding: string | null = $state(null);
	let error: string | null = $state(null);

	/** Shows what `action` answers, or its error, unless another video is shown by then. */
	async function attempt(action: () => Promise<Narration[]>) {
		const shown = videoId;
		busy = true;
		error = null;
		try {
			const answer = await action();
			if (shown === videoId) {
				narrations = answer;
			}
		} catch (cause) {
			if (shown === videoId) {
				error = cause instanceof Error ? cause.message : String(cause);
			}
		} finally {
			busy = false;
		}
	}

	function load() {
		void attempt(() => getNarrations(organisationId, videoId));
	}

	$effect(() => {
		if (organisationId && videoId) {
			narrations = null;
			editing = null;
			load();
		}
	});

	/** Saves through the form, which shows the error if saving fails. */
	async function save(input: NarrationInput, id: string | null) {
		const shown = videoId;
		const answer =
			id === null
				? await addNarration(organisationId, videoId, input)
				: await updateNarration(organisationId, id, input);
		if (shown === videoId) {
			narrations = answer;
			editing = null;
		}
	}

	function remove(narration: Narration) {
		if (confirm(`Delete the narration "${narration.title}", with its takes and its video?`)) {
			void attempt(() => deleteNarration(organisationId, narration.id));
		}
	}

	/** Saves a take through the recorder, which keeps it if saving fails. */
	async function saveTake(narration: Narration, take: RecordedTake) {
		const shown = videoId;
		const answer = await addTake(organisationId, narration.id, take);
		if (shown === videoId) {
			narrations = answer;
		}
	}

	function removeTake(take: NarrationTake) {
		if (confirm('Delete this take? The recording is gone then.')) {
			void attempt(() => deleteTake(organisationId, take.id));
		}
	}

	function stopEditing() {
		editing = null;
	}
</script>

{#snippet finished(narration: Narration)}
	{#snippet form(oncancel: (() => void) | null)}
		{#if narration.takes.some((take) => take.chosen)}
			<NarratedForm
				before={narration.rendering ?? narration.video}
				{wide}
				{hasSound}
				busy={busy || holding === narration.id}
				onrender={(input: NarratedInput) => {
					void attempt(() => makeNarratedVideo(organisationId, narration.id, input));
				}}
				{oncancel}
			/>
		{/if}
	{/snippet}
	<RenderedVideo
		{organisationId}
		what="video"
		title={narration.title}
		video={narration.video}
		rendering={narration.rendering}
		{busy}
		onload={load}
		onaccept={(id: string, accepted: boolean) => {
			void attempt(() => acceptNarratedVideo(organisationId, id, { accepted }));
		}}
		{form}
	/>
{/snippet}

{#snippet recording(narration: Narration)}
	{#if narration.preview?.kind === 'ready' && narration.guide?.kind === 'ready'}
		<NarrationRecorder
			{organisationId}
			previewId={narration.preview.id}
			partMs={narration.to_ms - narration.from_ms}
			lines={narration.guide.lines}
			takes={narration.takes}
			{busy}
			onrecorded={(take: RecordedTake) => saveTake(narration, take)}
			onhold={(holds: boolean) => {
				holding = holds ? narration.id : null;
			}}
			onchoose={(take: NarrationTake) => {
				void attempt(() => chooseTake(organisationId, take.id));
			}}
			ondelete={removeTake}
		/>
	{:else}
		{#if narration.takes.length > 0}
			<p class="muted">
				{narration.takes.length === 1
					? 'One take is kept. It is'
					: `${String(narration.takes.length)} takes are kept. They are`} shown once the guide voice and
				the picture are there.
			</p>
		{/if}
		{#if narration.preview?.kind === 'working'}
			<p class="muted">The picture to record against is being made.</p>
			{#if narration.guide?.kind !== 'working'}
				<button type="button" disabled={busy} onclick={load}>Look again</button>
			{/if}
		{:else if narration.preview?.kind !== 'ready' && narration.guide?.kind === 'ready'}
			{#if narration.preview}
				<p class="error">The picture could not be made: {narration.preview.reason}</p>
			{/if}
			<button
				type="button"
				class="primary"
				disabled={busy}
				onclick={() => {
					void attempt(() => askForPreview(organisationId, narration.id));
				}}>Get ready to record</button
			>
		{/if}
	{/if}
{/snippet}

<section>
	<h2>Narrations</h2>
	<p class="muted">
		What you say over a part of the video. Write the script first, to see that it fits. A computer's
		voice can read it aloud, only to time it: it is never in a finished video.
	</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if narrations}
		<ul>
			{#each narrations as narration (narration.id)}
				<li>
					{#if editing === narration.id}
						<NarrationForm
							{narration}
							{durationMs}
							onsave={(input: NarrationInput) => save(input, narration.id)}
							oncancel={stopEditing}
						/>
					{:else}
						<div>
							<strong>{narration.title}</strong>
							<span class="muted">{clock(narration.from_ms)} to {clock(narration.to_ms)}</span>
						</div>
						{#if narration.guide?.kind !== 'ready'}
							<p class={narration.spare_ms < 0 ? 'error' : 'muted'}>
								Takes about {clock(narration.spoken_ms)} to say, {narration.spare_ms < 0
									? `${clock(-narration.spare_ms)} longer than the part`
									: `which leaves ${clock(narration.spare_ms)}`}.
							</p>
							<ol>
								{#each narration.lines as line, index (index)}
									<li>{line.text}</li>
								{/each}
							</ol>
						{/if}
						<NarrationGuide
							{organisationId}
							{narration}
							busy={busy || holding === narration.id}
							onask={(language: string) => {
								void attempt(() => askForGuide(organisationId, narration.id, { language }));
							}}
							onload={load}
						/>
						{@render recording(narration)}
						{#if narration.video || narration.rendering || narration.takes.some((take) => take.chosen)}
							{@render finished(narration)}
						{/if}
						<div class="actions">
							<button
								type="button"
								disabled={busy || holding === narration.id}
								onclick={() => {
									editing = narration.id;
								}}>Edit</button
							>
							<button
								type="button"
								disabled={busy || holding === narration.id}
								onclick={() => {
									remove(narration);
								}}>Delete</button
							>
						</div>
					{/if}
				</li>
			{/each}
		</ul>
		{#if editing === 'new'}
			<NarrationForm
				narration={null}
				{durationMs}
				onsave={(input: NarrationInput) => save(input, null)}
				oncancel={stopEditing}
			/>
		{:else}
			<button
				type="button"
				onclick={() => {
					editing = 'new';
				}}>Add narration</button
			>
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
		margin: 0.75rem 0;
		padding: 0;
	}

	ul > li {
		border-top: 1px solid var(--border);
		padding: 0.75rem 0;
	}

	ol {
		list-style: none;
		margin: 0.5rem 0;
		padding-left: 0.75rem;
		border-left: 3px solid var(--border);
	}

	p {
		margin: 0.25rem 0;
	}

	.actions {
		display: flex;
		gap: 0.5rem;
	}

	.error {
		color: var(--danger);
	}
</style>
