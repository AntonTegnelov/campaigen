<script lang="ts">
	import { untrack } from 'svelte';
	import { graphicUrl } from '#lib/api/client.ts';
	import type { Graphic } from '#lib/api/generated/Graphic.ts';
	import type { PartContent } from '#lib/api/generated/PartContent.ts';
	import type { PartInput } from '#lib/api/generated/PartInput.ts';
	import type { StoryVideo } from '#lib/api/generated/StoryVideo.ts';
	import GraphicFields from './GraphicFields.svelte';
	import { moment, parseMoment } from './format.ts';

	interface Props {
		organisationId: string;
		/** What the part shows at first. */
		content: PartContent;
		line: string;
		videos: StoryVideo[];
		onsave: (input: PartInput) => Promise<void>;
		oncancel: () => void;
	}

	let props: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => props.content);
	const footage = start.kind === 'footage' ? start : null;

	let line = $state(untrack(() => props.line));
	let videoId = $state(footage?.video_id ?? '');
	let from = $state(moment(footage?.from_ms ?? 0));
	let to = $state(moment(footage?.to_ms ?? 0));
	let speed = $state(footage?.speed ?? 1);
	let graphic = $state.raw<Graphic | null>(start.kind === 'graphic' ? start.graphic : null);
	let seconds = $state(start.kind === 'graphic' ? start.duration_ms / 1000 : 3);
	let error: string | null = $state(null);
	/** The graphic that is shown: the one typed, once typing rests. */
	let shown = $state.raw<Graphic | null>(untrack(() => graphic));

	$effect(() => {
		const typed = graphic;
		const rest = setTimeout(() => {
			shown = typed;
		}, 500);
		return () => {
			clearTimeout(rest);
		};
	});
	let saving = $state(false);

	/** What the fields say; null when a moment cannot be read. */
	function content(): PartContent | null {
		if (graphic) {
			return { kind: 'graphic', graphic, duration_ms: Math.round(seconds * 1000) };
		}
		// The fields show tenths of a second; an end nobody touched is sent as it is.
		const fromMs =
			from === moment(footage?.from_ms ?? 0) ? (footage?.from_ms ?? 0) : parseMoment(from);
		const toMs = to === moment(footage?.to_ms ?? 0) ? (footage?.to_ms ?? 0) : parseMoment(to);
		if (fromMs === null || toMs === null) {
			return null;
		}
		return { kind: 'footage', video_id: videoId, from_ms: fromMs, to_ms: toMs, speed };
	}

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const wanted = content();
		if (!wanted) {
			error = 'Write a moment as minutes and seconds, such as 12:03.5, or with hours first.';
			return;
		}
		saving = true;
		error = null;
		try {
			await props.onsave({ content: wanted, line });
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	{#if graphic}
		{#if shown}
			{#key shown}
				<img
					src={graphicUrl(props.organisationId, shown)}
					alt="How the graphic will look"
					onerror={(event: Event) => {
						// It cannot be drawn yet, such as before its words are typed.
						(event.currentTarget as HTMLImageElement).hidden = true;
					}}
				/>
			{/key}
		{/if}
		<GraphicFields
			{graphic}
			onchange={(changed: Graphic) => {
				graphic = changed;
			}}
		/>
		<label>
			Shown for, in seconds
			<input type="number" bind:value={seconds} required min="0.5" max="60" step="0.1" />
		</label>
	{:else}
		<label>
			Video
			<select bind:value={videoId} required>
				{#each props.videos as video (video.id)}
					<option value={video.id}>{video.name}</option>
				{/each}
			</select>
		</label>
		<div class="pair">
			<label>
				From
				<input bind:value={from} required />
			</label>
			<label>
				To
				<input bind:value={to} required />
			</label>
		</div>
		<label>
			Times faster than filmed
			<input type="number" bind:value={speed} required min="1" max="5000" />
		</label>
	{/if}
	<label>
		What is said over it
		<textarea bind:value={line} rows="2" maxlength="300"></textarea>
	</label>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>Save</button>
		<button type="button" onclick={props.oncancel}>Cancel</button>
	</div>
</form>

<style>
	img {
		width: min(100%, 24rem);
		aspect-ratio: 16 / 9;
		border-radius: 0.25rem;
	}
</style>
