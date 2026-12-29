<script lang="ts">
	import { resolve } from '$app/paths';
	import { addStory, listStories } from '#lib/api/client.ts';
	import type { Story } from '#lib/api/generated/Story.ts';
	import type { StoryInput } from '#lib/api/generated/StoryInput.ts';
	import type { VideoSource } from '#lib/api/generated/VideoSource.ts';
	import { clock } from './format.ts';
	import StoryForm from './StoryForm.svelte';

	interface Props {
		organisationId: string;
		videos: VideoSource[];
	}

	let { organisationId, videos }: Props = $props();

	/** Null until loaded. */
	let stories = $state<Story[] | null>(null);
	let adding = $state(false);
	let error: string | null = $state(null);

	$effect(() => {
		const shown = organisationId;
		stories = null;
		listStories(shown).then(
			(loaded) => {
				if (shown === organisationId) {
					stories = loaded;
				}
			},
			(cause: unknown) => {
				error = cause instanceof Error ? cause.message : String(cause);
			}
		);
	});

	/** Saves through the form, which shows the error if saving fails. */
	async function add(input: StoryInput) {
		stories = await addStory(organisationId, input);
		adding = false;
	}
</script>

<section>
	<h2>Stories</h2>
	<p class="muted">
		A short video edited from hours of footage and what you write about the work: a day spent on one
		problem, or a drawing from the first line to the game.
	</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if stories}
		<ul>
			{#each stories as story (story.id)}
				<li>
					<a
						href={resolve('/o/[organisation]/stories/[story]', {
							organisation: organisationId,
							story: story.id
						})}>{story.title}</a
					>
					<span class="muted">
						{clock(story.length_ms)}, {story.ready
							? 'its footage was gone through'
							: 'its footage is not gone through yet'}
					</span>
				</li>
			{/each}
		</ul>
		{#if adding}
			<StoryForm
				story={null}
				{videos}
				onsave={add}
				oncancel={() => {
					adding = false;
				}}
			/>
		{:else if videos.length > 0}
			<button
				type="button"
				onclick={() => {
					adding = true;
				}}>Start a story</button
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

	li {
		border-top: 1px solid var(--border);
		padding: 0.625rem 0;
	}

	.error {
		color: var(--danger);
	}
</style>
