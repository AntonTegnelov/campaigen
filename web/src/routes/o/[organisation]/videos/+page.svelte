<script lang="ts">
	import { addWorker, checkWorker, listWorkers, removeWorker } from '#lib/api/client.ts';
	import type { WorkerSummary } from '#lib/api/generated/WorkerSummary.ts';
	import { formatDateTime } from '#lib/contacts.ts';
	import { session } from '#lib/session.svelte.ts';
	import { nonBlank } from '#lib/text.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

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
			workers = null;
			added = null;
			error = null;
			listWorkers(organisationId).then(
				(loaded) => {
					if (organisationId === params.organisation) {
						workers = loaded;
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

	/** Runs a change of the organisation's workers and shows them as they are then. */
	async function change(action: (organisationId: string) => Promise<WorkerSummary[]>) {
		const organisationId = params.organisation;
		busy = true;
		error = null;
		try {
			const changed = await action(organisationId);
			if (organisationId === params.organisation) {
				workers = changed;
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
		void change(async (organisationId) => {
			const answer = await addWorker(organisationId, { name: adding });
			if (organisationId === params.organisation) {
				added = { name: adding, token: answer.token };
				name = '';
			}
			return answer.workers;
		});
	}

	function remove(worker: WorkerSummary) {
		if (confirm(`Remove "${worker.name}"? Its token stops working at once.`)) {
			void change((organisationId) => removeWorker(organisationId, worker.id));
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
										<div class={tool.version === null ? 'error' : 'muted'}>
											{tool.name}: {tool.version ?? 'not found on that computer'}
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
										void change((organisationId) => checkWorker(organisationId, worker.id));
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
