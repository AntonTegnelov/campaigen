<script lang="ts">
	import { previewUrl, takeUrl, type RecordedTake } from '#lib/api/client.ts';
	import type { GuideLine } from '#lib/api/generated/GuideLine.ts';
	import type { NarrationTake } from '#lib/api/generated/NarrationTake.ts';
	import { formatDateTime } from '#lib/contacts.ts';
	import SpokenWords from './SpokenWords.svelte';

	interface Props {
		organisationId: string;
		previewId: string;
		/** How long the part of the video is. */
		partMs: number;
		/** The script with the times of the guide voice. */
		lines: GuideLine[];
		takes: NarrationTake[];
		busy: boolean;
		/** Saves a recording; fails when it is not saved. */
		onrecorded: (take: RecordedTake) => Promise<void>;
		/** Told whether there is a recording that would be lost with this component. */
		onhold: (holds: boolean) => void;
		onchoose: (take: NarrationTake) => void;
		ondelete: (take: NarrationTake) => void;
	}

	let {
		organisationId,
		previewId,
		partMs,
		lines,
		takes,
		busy,
		onrecorded,
		onhold,
		onchoose,
		ondelete
	}: Props = $props();

	/** How long recording goes on after the picture and the script end. */
	const TAIL_MS = 1000;

	type Doing =
		| { kind: 'nothing' }
		/** Down to the start; from null while the picture is loaded. */
		| { kind: 'counting'; left: number | null }
		| { kind: 'recording' }
		| { kind: 'saving' }
		| { kind: 'playing'; takeId: string };

	let doing: Doing = $state({ kind: 'nothing' });
	/** A recording that could not be saved yet. */
	let unsaved: RecordedTake | null = $state.raw(null);
	let atMs: number | null = $state(null);
	let error: string | null = $state(null);
	let video: HTMLVideoElement | null = $state(null);

	/** Ends what goes on without keeping it. */
	let abandon: () => void = () => undefined;
	let recorder: MediaRecorder | null = null;

	const endMs = $derived(Math.max(partMs, lines.at(-1)?.to_ms ?? 0) + TAIL_MS);
	/** The line being said or the next one, and the last one when all were. */
	const current = $derived.by(() => {
		const now = atMs ?? 0;
		const place = lines.findIndex((line) => now < line.to_ms);
		return place === -1 ? lines.length - 1 : place;
	});

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	/** Lights the words by the clock from now on, as long as `still` holds. */
	function light(still: () => boolean) {
		const startedAt = performance.now();
		const step = () => {
			if (still()) {
				atMs = performance.now() - startedAt;
				requestAnimationFrame(step);
			}
		};
		step();
	}

	/** Loads all of the picture, so it neither starts late nor stalls. */
	async function loadPicture(shown: HTMLVideoElement) {
		if (shown.src.startsWith('blob:')) {
			return;
		}
		const response = await fetch(previewUrl(organisationId, previewId));
		if (!response.ok) {
			throw new Error('the picture could not be loaded');
		}
		const picture = URL.createObjectURL(await response.blob());
		await new Promise((resolve, reject) => {
			shown.oncanplaythrough = resolve;
			shown.onerror = () => {
				reject(new Error('the picture cannot be played'));
			};
			shown.src = picture;
		});
	}

	function rest() {
		doing = { kind: 'nothing' };
		atMs = null;
		video?.pause();
		abandon = () => undefined;
	}

	async function save(take: RecordedTake) {
		doing = { kind: 'saving' };
		unsaved = take;
		error = null;
		try {
			await onrecorded(take);
			unsaved = null;
		} catch (cause) {
			error = `The take is not saved yet: ${message(cause)}`;
		}
		rest();
	}

	async function record() {
		error = null;
		const attempt = { abandoned: false };
		let microphone: MediaStream | null = null;
		const release = () => {
			microphone?.getTracks().forEach((track) => {
				track.stop();
			});
		};
		doing = { kind: 'counting', left: null };
		abandon = () => {
			attempt.abandoned = true;
			release();
			recorder = null;
			rest();
		};
		try {
			// As it sounds: what helps a call along spoils a narration.
			microphone = await navigator.mediaDevices.getUserMedia({
				audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false }
			});
			if (!video) {
				return;
			}
			const shown = video;
			await loadPicture(shown);
			for (let left = 3; left > 0 && !attempt.abandoned; left--) {
				doing = { kind: 'counting', left };
				await new Promise((resolve) => setTimeout(resolve, 1000));
			}
			if (attempt.abandoned) {
				release();
				return;
			}
			const mimeType = ['audio/webm;codecs=opus', 'audio/mp4'].find((type) =>
				MediaRecorder.isTypeSupported(type)
			);
			const recording = new MediaRecorder(microphone, { mimeType, audioBitsPerSecond: 128_000 });
			recorder = recording;
			const pieces: Blob[] = [];
			const script = lines.map((line) => line.words.map((word) => word.text).join(' ')).join('\n');
			let offsetMs = 0;
			recording.ondataavailable = (event) => {
				pieces.push(event.data);
			};
			recording.onstop = () => {
				release();
				recorder = null;
				if (!attempt.abandoned) {
					void save({ sound: new Blob(pieces, { type: recording.mimeType }), offsetMs, script });
				}
			};
			const started = new Promise<number>((resolve) => {
				recording.onstart = () => {
					resolve(performance.now());
				};
			});
			shown.currentTime = 0;
			recording.start();
			const startedAt = await started;
			await shown.play();
			offsetMs = Math.round(performance.now() - startedAt);
			// By a timer, which also runs while the page is hidden.
			const end = setTimeout(stop, endMs);
			recording.addEventListener('stop', () => {
				clearTimeout(end);
			});
			doing = { kind: 'recording' };
			light(() => recorder === recording);
		} catch (cause) {
			if (!attempt.abandoned) {
				abandon();
				error = `Nothing was recorded: ${message(cause)}`;
			}
		}
	}

	function throwAway() {
		abandon();
	}

	/** Ends the recording and keeps it. */
	function stop() {
		recorder?.stop();
	}

	async function play(take: NarrationTake) {
		error = null;
		const sound = new Audio(takeUrl(organisationId, take.id));
		const listening = { on: true };
		doing = { kind: 'playing', takeId: take.id };
		abandon = () => {
			listening.on = false;
			sound.pause();
			rest();
		};
		sound.onended = abandon;
		try {
			await sound.play();
			// The picture starts as far into the take as it did when it was recorded.
			setTimeout(() => {
				if (listening.on && video) {
					video.currentTime = 0;
					void video.play();
				}
			}, take.offset_ms);
		} catch (cause) {
			if (listening.on) {
				abandon();
				error = message(cause);
			}
		}
	}

	$effect(() => {
		onhold(unsaved !== null || !['nothing', 'playing'].includes(doing.kind));
	});

	$effect(() => () => {
		abandon();
		onhold(false);
		if (video?.src.startsWith('blob:')) {
			URL.revokeObjectURL(video.src);
		}
	});
</script>

<div class="stage">
	<video
		bind:this={video}
		src={previewUrl(organisationId, previewId)}
		muted
		playsinline
		preload="auto"
	></video>
	{#if doing.kind === 'counting'}
		<div class="count" role="status">{doing.left ?? 'Loading'}</div>
	{/if}
	{#if doing.kind === 'recording' || doing.kind === 'counting'}
		<div class="script">
			<SpokenWords words={lines[current].words} {atMs} />
			{#if current + 1 < lines.length}
				<div class="next"><SpokenWords words={lines[current + 1].words} atMs={null} /></div>
			{/if}
		</div>
	{/if}
</div>
{#if error}
	<p class="error" role="alert">{error}</p>
{/if}
<div class="actions">
	{#if doing.kind === 'recording'}
		<button type="button" class="primary" onclick={stop}>Stop and keep</button>
		<button type="button" onclick={throwAway}>Throw away</button>
	{:else if doing.kind === 'counting'}
		<button type="button" onclick={throwAway}>Cancel</button>
	{:else if doing.kind === 'saving'}
		<span class="muted">Saving the take</span>
	{:else if unsaved}
		{@const kept = unsaved}
		<button
			type="button"
			class="primary"
			onclick={() => {
				void save(kept);
			}}>Save the take</button
		>
		<button
			type="button"
			onclick={() => {
				unsaved = null;
				error = null;
			}}>Throw away</button
		>
	{:else if doing.kind === 'nothing'}
		<button
			type="button"
			class="primary"
			disabled={busy}
			onclick={() => {
				void record();
			}}>{takes.length > 0 ? 'Record another take' : 'Record'}</button
		>
		<span class="muted">Use headphones or a quiet room; the guide voice stays silent.</span>
	{/if}
</div>
{#if takes.length > 0}
	<ul>
		{#each takes as take (take.id)}
			<li>
				<span>
					{formatDateTime(take.recorded_at)}{take.recorded_by ? `, ${take.recorded_by}` : ''}
					{#if take.chosen}<strong>Used</strong>{/if}
					{#if take.outdated}<span class="error">of the script before it changed</span>{/if}
				</span>
				{#if doing.kind === 'playing' && doing.takeId === take.id}
					<button type="button" onclick={throwAway}>Stop</button>
				{:else}
					<button
						type="button"
						disabled={doing.kind !== 'nothing'}
						onclick={() => {
							void play(take);
						}}>Play</button
					>
				{/if}
				{#if !take.chosen}
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							onchoose(take);
						}}>Use this one</button
					>
				{/if}
				<button
					type="button"
					class="link"
					disabled={busy || doing.kind !== 'nothing'}
					onclick={() => {
						ondelete(take);
					}}>Delete</button
				>
			</li>
		{/each}
	</ul>
{/if}

<style>
	.stage {
		position: relative;
		width: fit-content;
		max-width: 100%;
		margin: 0.75rem 0;
	}

	video {
		display: block;
		max-width: 100%;
		max-height: 30rem;
		border-radius: 0.25rem;
		background: black;
	}

	.script,
	.count {
		position: absolute;
		color: white;
		background: rgb(0 0 0 / 70%);
	}

	.script {
		inset: auto 0 0;
		padding: 0.75rem 1rem;
		font-size: 1.375rem;
	}

	.next {
		margin-top: 0.25rem;
		font-size: 1rem;
		opacity: 0.7;
	}

	.count {
		top: 1rem;
		right: 1rem;
		padding: 0.25rem 1rem;
		border-radius: 0.25rem;
		font-size: 2rem;
		font-weight: 600;
	}

	.actions,
	li {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.5rem;
	}

	ul {
		list-style: none;
		margin: 0.75rem 0;
		padding: 0;
	}

	li {
		padding: 0.25rem 0;
	}

	.error {
		color: var(--danger);
	}
</style>
