<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import {
		deleteStory,
		listStories,
		listVideoSources,
		prepareStory,
		updateStory
	} from '#lib/api/client.ts';
	import type { Story } from '#lib/api/generated/Story.ts';
	import type { StoryInput } from '#lib/api/generated/StoryInput.ts';
	import type { StoryVideo } from '#lib/api/generated/StoryVideo.ts';
	import type { TranscriptState } from '#lib/api/generated/TranscriptState.ts';
	import type { VideoSource } from '#lib/api/generated/VideoSource.ts';
	import { session } from '#lib/session.svelte.ts';
	import { clock } from '#lib/video/format.ts';
	import StoryForm from '#lib/video/StoryForm.svelte';
	import StoryMoments from '#lib/video/StoryMoments.svelte';
	import StoryPlan from '#lib/video/StoryPlan.svelte';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	let stories = $state<Story[] | null>(null);
	let videos: VideoSource[] = $state([]);
	let editing = $state(false);
	let busy = $state(false);
	let error: string | null = $state(null);

	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);
	const story = $derived(stories?.find((candidate) => candidate.id === params.story) ?? null);
	const states = $derived(
		story?.videos
			.flatMap((video) => [video.look, video.transcript])
			.filter((each) => each !== null) ?? []
	);
	const working = $derived(states.some((state) => state.kind === 'working'));
	const stopped = $derived(states.some((state) => state.kind === 'stopped'));

	/** Shows the stories `action` answers with, or its error. */
	async function attempt(action: (organisationId: string) => Promise<Story[]>): Promise<boolean> {
		const shown = params.organisation;
		busy = true;
		error = null;
		try {
			const answer = await action(shown);
			if (shown === params.organisation) {
				stories = answer;
			}
			return true;
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
			return false;
		} finally {
			busy = false;
		}
	}

	$effect(() => {
		if (organisation && params.story) {
			stories = null;
			editing = false;
			void attempt(async (organisationId) => {
				const [found, all] = await Promise.all([
					listStories(organisationId),
					listVideoSources(organisationId)
				]);
				videos = all;
				return found;
			});
		}
	});

	/** Saves through the form, which shows the error if saving fails. */
	async function save(input: StoryInput) {
		stories = await updateStory(params.organisation, params.story, input);
		editing = false;
	}

	async function remove(title: string) {
		if (confirm(`Delete the story "${title}"? Its videos stay.`)) {
			const deleted = await attempt((organisationId) => deleteStory(organisationId, params.story));
			if (deleted) {
				await goto(resolve('/o/[organisation]/videos', { organisation: params.organisation }));
			}
		}
	}

	/** How far one part of going through a video has come. */
	function describe(what: string, state: TranscriptState): string {
		switch (state.kind) {
			case 'finished':
				return `${what}: done`;
			case 'working':
				return `${what}: under way`;
			case 'stopped':
				return `${what} stopped: ${state.reason}`;
		}
	}
</script>

{#snippet progress(video: StoryVideo)}
	{#if video.look}
		<div class={video.look.kind === 'stopped' ? 'error' : 'muted'}>
			{describe('Taking pictures', video.look)}
		</div>
	{:else}
		<div class="muted">
			Waiting for a computer that has it. Add it there again with campaigen-worker add.
		</div>
	{/if}
	{#if !video.has_sound}
		<div class="muted">It has no sound to transcribe</div>
	{:else if video.transcript}
		<div class={video.transcript.kind === 'stopped' ? 'error' : 'muted'}>
			{describe('Writing down what is said', video.transcript)}
		</div>
	{/if}
{/snippet}

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<p>
		<a href={resolve('/o/[organisation]/videos', { organisation: params.organisation })}>Videos</a>
	</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if story}
		<h1>{story.title}</h1>
		<section>
			{#if editing}
				<StoryForm
					{story}
					{videos}
					onsave={save}
					oncancel={() => {
						editing = false;
					}}
				/>
			{:else}
				<p class="account">{story.account}</p>
				<p class="muted">About {clock(story.length_ms)} long</p>
				<div class="actions">
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							editing = true;
						}}>Edit</button
					>
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							void remove(story.title);
						}}>Delete</button
					>
				</div>
			{/if}
		</section>
		<section>
			<h2>Made from</h2>
			<ol>
				{#each story.videos as video (video.id)}
					<li>
						<a
							href={resolve('/o/[organisation]/videos/[video]', {
								organisation: params.organisation,
								video: video.id
							})}>{video.name}</a
						>
						<span class="muted"
							>{clock(video.duration_ms)}{video.worker ? `, on ${video.worker}` : ''}</span
						>
						{@render progress(video)}
					</li>
				{:else}
					<li class="muted">Its videos were forgotten. Edit the story to choose others.</li>
				{/each}
			</ol>
			<div class="actions">
				{#if working}
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							void attempt(listStories);
						}}>Look again</button
					>
				{/if}
				{#if stopped}
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							void attempt((organisationId) => prepareStory(organisationId, story.id));
						}}>Try again</button
					>
				{/if}
			</div>
		</section>
		<StoryMoments
			organisationId={params.organisation}
			storyId={params.story}
			videos={story.videos}
			ready={story.ready}
		/>
		<StoryPlan
			organisationId={params.organisation}
			storyId={params.story}
			title={story.title}
			videos={story.videos}
		/>
	{:else if stories}
		<p class="muted">This story does not exist any more.</p>
	{/if}
{/if}

<style>
	h1 {
		margin-top: 0;
	}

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

	.account {
		margin-top: 0;
		white-space: pre-line;
	}

	ol {
		margin: 0.75rem 0;
		padding-left: 1.25rem;
	}

	li {
		padding: 0.375rem 0;
	}

	.actions {
		display: flex;
		gap: 0.5rem;
	}

	.error {
		color: var(--danger);
	}
</style>
