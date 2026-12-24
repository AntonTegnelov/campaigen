<script lang="ts">
	import { resolve } from '$app/paths';
	import { listVideoSources, readTranscript, startTranscript } from '#lib/api/client.ts';
	import type { TranscriptLine } from '#lib/api/generated/TranscriptLine.ts';
	import type { VideoSource } from '#lib/api/generated/VideoSource.ts';
	import { session } from '#lib/session.svelte.ts';
	import { clock, describeTranscript, languageName, languages } from '#lib/video/format.ts';
	import VideoCuts from '#lib/video/VideoCuts.svelte';
	import VideoNarrations from '#lib/video/VideoNarrations.svelte';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	/** Null until loaded, and when there is no such video. */
	let video: VideoSource | null = $state(null);
	let loaded = $state(false);
	let lines: TranscriptLine[] = $state([]);
	let nextFromMs: number | null = $state(null);
	let typed = $state('');
	/** What the lines shown were searched for. */
	let search = $state('');
	let language = $state(languages[0].code);
	let busy = $state(false);
	let error: string | null = $state(null);

	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	/** Runs `action` and shows its error, unless another video is shown by then. */
	async function attempt(action: (organisationId: string, videoId: string) => Promise<() => void>) {
		const { organisation: organisationId, video: videoId } = params;
		busy = true;
		error = null;
		try {
			const show = await action(organisationId, videoId);
			if (organisationId === params.organisation && videoId === params.video) {
				show();
			}
		} catch (cause) {
			if (organisationId === params.organisation && videoId === params.video) {
				error = message(cause);
			}
		} finally {
			busy = false;
		}
	}

	function load() {
		void attempt(async (organisationId, videoId) => {
			const videos = await listVideoSources(organisationId);
			const found = videos.find((candidate) => candidate.id === videoId) ?? null;
			const page = found ? await readTranscript(organisationId, videoId, 0, '') : null;
			return () => {
				video = found;
				language = found?.transcript?.language ?? languages[0].code;
				loaded = true;
				search = '';
				lines = page?.lines ?? [];
				nextFromMs = page?.next_from_ms ?? null;
			};
		});
	}

	$effect(() => {
		if (organisation && params.video) {
			loaded = false;
			video = null;
			load();
		}
	});

	function find(event: SubmitEvent) {
		event.preventDefault();
		const wanted = typed.trim();
		void attempt(async (organisationId, videoId) => {
			const page = await readTranscript(organisationId, videoId, 0, wanted);
			return () => {
				search = wanted;
				lines = page.lines;
				nextFromMs = page.next_from_ms;
			};
		});
	}

	function more(fromMs: number) {
		void attempt(async (organisationId, videoId) => {
			const page = await readTranscript(organisationId, videoId, fromMs, search);
			return () => {
				lines = [...lines, ...page.lines];
				nextFromMs = page.next_from_ms;
			};
		});
	}

	function transcribe(event: SubmitEvent) {
		event.preventDefault();
		void attempt(async (organisationId, videoId) => {
			const videos = await startTranscript(organisationId, videoId, { language });
			return () => {
				video = videos.find((candidate) => candidate.id === videoId) ?? null;
				load();
			};
		});
	}

	/** Shows a line that was corrected in a cut as it is now, or not at all. */
	function showCorrected(line: TranscriptLine, corrected: TranscriptLine | null) {
		lines = lines.flatMap((shown) => {
			const same = shown.from_ms === line.from_ms && shown.position === line.position;
			return same ? (corrected ?? []) : shown;
		});
	}
</script>

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<p>
		<a href={resolve('/o/[organisation]/videos', { organisation: params.organisation })}>Videos</a>
	</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if video}
		{@const working = video.transcript?.state.kind === 'working'}
		<h1>{video.name}</h1>
		<p class="muted">
			{video.brand}, {clock(video.duration_ms)}, {video.worker
				? `on ${video.worker}`
				: 'on a computer whose worker was removed'}
		</p>
		<!-- The id from the address: video.id changes with every load, which would close open forms. -->
		{#if video.transcript?.state.kind === 'finished'}
			<VideoCuts
				organisationId={organisation.id}
				videoId={params.video}
				durationMs={video.duration_ms}
				wide={video.width * 16 > video.height * 9}
				oncorrected={showCorrected}
			/>
		{/if}
		<VideoNarrations
			organisationId={organisation.id}
			videoId={params.video}
			durationMs={video.duration_ms}
			wide={video.width * 16 > video.height * 9}
			hasSound={video.has_sound}
		/>
		<section>
			<h2>What is said</h2>
			{#if video.transcript}
				<p class={video.transcript.state.kind === 'stopped' ? 'error' : 'muted'}>
					{describeTranscript(video.transcript, video.duration_ms)}
					{#if working}
						<button type="button" class="link" disabled={busy} onclick={load}>Look again</button>
					{/if}
				</p>
			{/if}
			{#if !video.has_sound}
				<p class="muted">This video has no sound to transcribe.</p>
			{:else if !working}
				<form onsubmit={transcribe}>
					<label>
						Spoken language
						<select bind:value={language}>
							{#each languages as option (option.code)}
								<option value={option.code}>{option.name}</option>
							{/each}
							{#if !languages.some((option) => option.code === language)}
								<option value={language}>{languageName(language)}</option>
							{/if}
						</select>
					</label>
					<button type="submit" disabled={busy || !video.worker}>
						{video.transcript?.state.kind === 'finished' ? 'Transcribe again' : 'Transcribe'}
					</button>
				</form>
				{#if video.transcript?.state.kind === 'finished'}
					<p class="muted">Transcribing again starts over, and corrected words are lost.</p>
				{/if}
			{/if}
			{#if video.transcript && video.transcript.done_ms > 0}
				<form onsubmit={find} role="search">
					<label>
						Find
						<input type="search" bind:value={typed} />
					</label>
					<button type="submit" disabled={busy}>Search</button>
				</form>
				<ol>
					{#each lines as line, index (index)}
						<li><span class="time">{clock(line.from_ms)}</span> {line.text}</li>
					{:else}
						<li class="muted">
							{search ? `Nobody says "${search}" within one line.` : 'Nobody speaks here.'}
						</li>
					{/each}
				</ol>
				{#if nextFromMs !== null}
					{@const from = nextFromMs}
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							more(from);
						}}>Show more</button
					>
				{/if}
			{/if}
		</section>
	{:else if loaded}
		<p class="muted">This video was forgotten.</p>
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
	}

	h2 {
		margin: 0;
		font-size: 1.25rem;
	}

	form {
		display: flex;
		flex-wrap: wrap;
		gap: 0.75rem;
		align-items: end;
		margin: 0.75rem 0;
	}

	ol {
		list-style: none;
		margin: 0.75rem 0;
		padding: 0;
	}

	li {
		padding: 0.25rem 0;
	}

	.time {
		display: inline-block;
		min-width: 4.5rem;
		color: var(--muted);
		font-variant-numeric: tabular-nums;
	}

	.error {
		color: var(--danger);
	}
</style>
