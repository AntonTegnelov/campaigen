<script lang="ts">
	import { resolve } from '$app/paths';
	import {
		addWorker,
		checkWorker,
		deleteVideoSource,
		listVideoSources,
		listWorkers,
		removeWorker
	} from '#lib/api/client.ts';
	import type { VideoSource } from '#lib/api/generated/VideoSource.ts';
	import type { WorkerSummary } from '#lib/api/generated/WorkerSummary.ts';
	import { formatDateTime } from '#lib/contacts.ts';
	import { session } from '#lib/session.svelte.ts';
	import { nonBlank } from '#lib/text.ts';
	import { clock, describeTranscript } from '#lib/video/format.ts';
	import Stories from '#lib/video/Stories.svelte';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	let videos: VideoSource[] | null = $state(null);
	let workers: WorkerSummary[] | null = $state(null);
	let name = $state('');
	/** The worker just added and its token, shown until the page is left. */
	let added: { name: string; token: string } | null = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);

	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	$effect(() => {
		if (organisation) {
			const organisationId = organisation.id;
			videos = null;
			workers = null;
			added = null;
			error = null;
			Promise.all([listVideoSources(organisationId), listWorkers(organisationId)]).then(
				([loadedVideos, loadedWorkers]) => {
					if (organisationId === params.organisation) {
						videos = loadedVideos;
						workers = loadedWorkers;
					}
				},
				(cause: unknown) => {
					if (organisationId === params.organisation) {
						error = message(cause);
					}
				}
			);
		}
	});

	/** Runs a change, then has `show` show what it answered. */
	async function change<T>(
		action: (organisationId: string) => Promise<T>,
		show: (answer: T) => void
	) {
		const organisationId = params.organisation;
		busy = true;
		error = null;
		try {
			const answer = await action(organisationId);
			if (organisationId === params.organisation) {
				show(answer);
			}
		} catch (cause) {
			error = message(cause);
		} finally {
			busy = false;
		}
	}

	function add(event: SubmitEvent) {
		event.preventDefault();
		const adding = name;
		void change(
			(organisationId) => addWorker(organisationId, { name: adding }),
			(answer) => {
				added = { name: adding, token: answer.token };
				name = '';
				workers = answer.workers;
			}
		);
	}

	function remove(worker: WorkerSummary) {
		if (confirm(`Remove "${worker.name}"? Its token stops working at once.`)) {
			void change(
				async (organisationId) => {
					const left = await removeWorker(organisationId, worker.id);
					return { workers: left, videos: await listVideoSources(organisationId) };
				},
				(changed) => {
					workers = changed.workers;
					videos = changed.videos;
				}
			);
		}
	}

	function showWorkers(changed: WorkerSummary[]) {
		workers = changed;
	}

	function forget(video: VideoSource) {
		if (
			confirm(
				`Forget "${video.name}", with its transcript, shorts and narrations? The file itself is not touched.`
			)
		) {
			void change(
				(organisationId) => deleteVideoSource(organisationId, video.id),
				(changed) => {
					videos = changed;
				}
			);
		}
	}
</script>

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<h1>Videos</h1>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	<section>
		<h2>Source videos</h2>
		<p class="muted">
			What shorts are made from. Add one on the computer that has it, with
			<code>campaigen-worker add "file" --brand "Aeriasong"</code>. The file stays there.
		</p>
		{#if videos}
			<ul>
				{#each videos as video (video.id)}
					<li>
						<div class="row">
							<div>
								<a
									href={resolve('/o/[organisation]/videos/[video]', {
										organisation: params.organisation,
										video: video.id
									})}><strong>{video.name}</strong></a
								>
								<span class="muted">{video.brand}</span>
								<div class="muted">
									{clock(video.duration_ms)}, {video.width} by {video.height}{video.has_sound
										? ''
										: ', without sound'},
									{video.worker ? `on ${video.worker}` : 'on a computer whose worker was removed'}
								</div>
								{#if video.transcript}
									<div class={video.transcript.state.kind === 'stopped' ? 'error' : 'muted'}>
										{describeTranscript(video.transcript, video.duration_ms)}
									</div>
								{/if}
							</div>
							<div class="row-actions">
								<button
									type="button"
									class="link"
									disabled={busy}
									onclick={() => {
										forget(video);
									}}>Forget</button
								>
							</div>
						</div>
					</li>
				{:else}
					<li class="muted">No video has been added yet.</li>
				{/each}
			</ul>
		{/if}
	</section>

	{#if videos}
		<Stories organisationId={organisation.id} {videos} />
	{/if}
	<section>
		<h2>Workers</h2>
		<p class="muted">
			Videos are edited on the team's own computers. A worker is the program that does it there; the
			footage stays on that computer.
		</p>
		{#if added}
			<div class="token" role="status">
				<p>
					<strong>{added.name}</strong> is added. Start <code>campaigen-worker run</code> on its computer
					with these settings. The token is shown only now.
				</p>
				<pre>CAMPAIGEN_SERVER={location.origin}
CAMPAIGEN_WORKER_TOKEN={added.token}</pre>
			</div>
		{/if}
		{#if workers && workers.length > 0}
			<ul>
				{#each workers as worker (worker.id)}
					<li>
						<div class="row">
							<div>
								<strong>{worker.name}</strong>
								<span class="muted"
									>{worker.last_seen_at
										? `last seen ${formatDateTime(worker.last_seen_at)}`
										: 'not started yet'}</span
								>
								{#if worker.check?.status === 'done'}
									{#each worker.check.tools as tool (tool.name)}
										<div class={tool.version === null && !tool.optional ? 'error' : 'muted'}>
											{tool.name}: {tool.version ??
												(tool.optional
													? 'not found on that computer; only narrations need it'
													: 'not found on that computer')}
										</div>
									{/each}
								{:else if worker.check?.status === 'failed'}
									<div class="error">Checking its programs failed: {worker.check.reason}</div>
								{:else if worker.check}
									<div class="muted">Its programs are checked when it runs</div>
								{/if}
							</div>
							<div class="row-actions">
								<button
									type="button"
									class="link"
									disabled={busy || worker.check?.status === 'waiting'}
									onclick={() => {
										void change(
											(organisationId) => checkWorker(organisationId, worker.id),
											showWorkers
										);
									}}>Check again</button
								>
								<button
									type="button"
									class="link"
									disabled={busy}
									onclick={() => {
										remove(worker);
									}}>Remove</button
								>
							</div>
						</div>
					</li>
				{/each}
			</ul>
		{/if}
		<form onsubmit={add}>
			<label>
				Name of the computer
				<input bind:value={name} required maxlength="200" pattern={nonBlank} />
			</label>
			<button type="submit" disabled={busy}>Add worker</button>
		</form>
	</section>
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

	ul {
		list-style: none;
		margin: 0.75rem 0;
		padding: 0;
	}

	li {
		border-top: 1px solid var(--border);
		padding: 0.625rem 0;
	}

	.row {
		display: flex;
		justify-content: space-between;
		gap: 1rem;
	}

	.row-actions {
		display: flex;
		gap: 0.75rem;
		align-items: flex-start;
	}

	.token {
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 0 1rem;
		margin: 0.75rem 0;
	}

	pre {
		overflow-x: auto;
		user-select: all;
	}

	form {
		display: flex;
		flex-wrap: wrap;
		gap: 0.75rem;
		align-items: end;
	}

	.error {
		color: var(--danger);
	}
</style>
