<script lang="ts">
	import {
		addNarration,
		askForGuide,
		deleteNarration,
		getNarrations,
		updateNarration
	} from '#lib/api/client.ts';
	import type { Narration } from '#lib/api/generated/Narration.ts';
	import type { NarrationInput } from '#lib/api/generated/NarrationInput.ts';
	import { clock } from './format.ts';
	import NarrationForm from './NarrationForm.svelte';
	import NarrationGuide from './NarrationGuide.svelte';

	interface Props {
		organisationId: string;
		videoId: string;
		durationMs: number;
	}

	let { organisationId, videoId, durationMs }: Props = $props();

	/** Null until loaded. */
	let narrations = $state<Narration[] | null>(null);
	/** The narration whose form is open, or 'new'. */
	let editing: string | null = $state(null);
	let busy = $state(false);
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
		if (confirm(`Delete the narration "${narration.title}"?`)) {
			void attempt(() => deleteNarration(organisationId, narration.id));
		}
	}

	function stopEditing() {
		editing = null;
	}
</script>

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
							{busy}
							onask={(language: string) => {
								void attempt(() => askForGuide(organisationId, narration.id, { language }));
							}}
							onload={load}
						/>
						<div class="actions">
							<button
								type="button"
								disabled={busy}
								onclick={() => {
									editing = narration.id;
								}}>Edit</button
							>
							<button
								type="button"
								disabled={busy}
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
