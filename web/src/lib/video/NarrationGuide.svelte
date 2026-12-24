<script lang="ts">
	import { guideSoundUrl } from '#lib/api/client.ts';
	import type { Narration } from '#lib/api/generated/Narration.ts';
	import { clock, languageName, languages } from './format.ts';
	import SpokenScript from './SpokenScript.svelte';

	interface Props {
		organisationId: string;
		narration: Narration;
		busy: boolean;
		onask: (language: string) => void;
		onload: () => void;
	}

	let { organisationId, narration, busy, onask, onload }: Props = $props();

	const guide = $derived(narration.guide);
	/** A voice has to know the language before it reads. */
	const spoken = languages.filter((language) => language.code !== 'auto');

	let language = $state(spoken[0].code);
	let audio: HTMLAudioElement | null = $state(null);
	let atMs: number | null = $state(null);
	let error: string | null = $state(null);

	/** Follows the sound while it plays, word by word. */
	function follow() {
		if (audio && !audio.paused && !audio.ended) {
			atMs = audio.currentTime * 1000;
			requestAnimationFrame(follow);
		}
	}

	async function play() {
		error = null;
		const started = new Audio(guideSoundUrl(organisationId, narration.id));
		started.onended = stop;
		audio = started;
		try {
			await started.play();
			follow();
		} catch (cause) {
			// Stopping it before it plays is no failure.
			if (audio === started) {
				stop();
				error = cause instanceof Error ? cause.message : String(cause);
			}
		}
	}

	function stop() {
		audio?.pause();
		audio = null;
		atMs = null;
	}

	$effect(() => stop);
</script>

{#if guide?.kind === 'ready'}
	<p class={guide.spare_ms < 0 ? 'error' : 'muted'}>
		The guide voice takes {clock(guide.spoken_ms)} in {languageName(guide.language)}, {guide.spare_ms <
		0
			? `${clock(-guide.spare_ms)} longer than the part`
			: `which leaves ${clock(guide.spare_ms)}`}.
	</p>
	{#if guide.failure}
		<p class="error">Reading it again failed, so this is the one from before: {guide.failure}</p>
	{/if}
	<SpokenScript lines={guide.lines} {atMs} />
	{#if audio}
		<button type="button" onclick={stop}>Stop</button>
	{:else}
		<button
			type="button"
			disabled={busy}
			onclick={() => {
				void play();
			}}>Listen</button
		>
	{/if}
{:else if guide?.kind === 'working'}
	<p class="muted">The guide voice is reading the script.</p>
	<button type="button" disabled={busy} onclick={onload}>Look again</button>
{:else if guide}
	<p class="error">The guide voice stopped: {guide.reason}</p>
{/if}
{#if error}
	<p class="error" role="alert">{error}</p>
{/if}
{#if guide?.kind !== 'working'}
	<form
		onsubmit={(event) => {
			event.preventDefault();
			stop();
			onask(language);
		}}
	>
		<label>
			Language of the script
			<select bind:value={language}>
				{#each spoken as option (option.code)}
					<option value={option.code}>{option.name}</option>
				{/each}
			</select>
		</label>
		<button type="submit" disabled={busy}>
			{guide?.kind === 'ready' ? 'Read it aloud again' : 'Read it aloud'}
		</button>
	</form>
{/if}

<style>
	p {
		margin: 0.25rem 0;
	}

	form {
		display: flex;
		flex-wrap: wrap;
		gap: 0.75rem;
		align-items: end;
		margin: 0.75rem 0;
	}

	.error {
		color: var(--danger);
	}
</style>
