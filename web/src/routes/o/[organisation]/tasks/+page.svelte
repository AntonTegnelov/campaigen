<script lang="ts">
	import {
		createTask,
		deleteTask,
		getTasks,
		listBrands,
		listCampaigns,
		setTaskDone,
		updateTask
	} from '#lib/api/client.ts';
	import type { Brand } from '#lib/api/generated/Brand.ts';
	import type { Campaign } from '#lib/api/generated/Campaign.ts';
	import type { Task } from '#lib/api/generated/Task.ts';
	import type { TaskBoard } from '#lib/api/generated/TaskBoard.ts';
	import type { TaskInput } from '#lib/api/generated/TaskInput.ts';
	import TaskForm from '#lib/planning/TaskForm.svelte';
	import { formatDate } from '#lib/planning/timing.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	type Editing = { kind: 'new' } | { kind: 'task'; id: string } | null;

	let board = $state<TaskBoard | null>(null);
	let brands: Brand[] = $state([]);
	let campaigns: Campaign[] = $state([]);
	/** Whether `brands` and `campaigns` hold the current organisation's lists. */
	let planLoaded = $state(false);
	let editing: Editing = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);
	let latestRequest = 0;

	/** The organisation in the URL, if the user is a member of it. */
	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);
	const openTasks = $derived(board?.tasks.filter((task) => !task.done) ?? []);
	const doneTasks = $derived(board?.tasks.filter((task) => task.done) ?? []);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	/** Sends a request answering with the board; only the newest answer is shown. */
	async function request(action: (organisationId: string) => Promise<TaskBoard>, isChange = true) {
		const number = ++latestRequest;
		const organisationId = params.organisation;
		const next = await action(organisationId);
		if (organisationId !== params.organisation) {
			return;
		}
		if (number === latestRequest) {
			board = next;
		} else if (isChange) {
			// A newer request may have been answered from a snapshot taken before
			// this change committed; read again so the page shows both.
			refresh();
		}
	}

	function refresh() {
		request(getTasks, false).catch((cause: unknown) => {
			error = message(cause);
		});
	}

	$effect(() => {
		if (organisation) {
			const organisationId = organisation.id;
			board = null;
			brands = [];
			campaigns = [];
			planLoaded = false;
			editing = null;
			error = null;
			refresh();
			Promise.all([listBrands(organisationId), listCampaigns(organisationId)])
				.then(([loadedBrands, loadedCampaigns]) => {
					if (organisationId === params.organisation) {
						brands = loadedBrands;
						campaigns = loadedCampaigns;
						planLoaded = true;
					}
				})
				.catch((cause: unknown) => {
					error = message(cause);
				});
		}
	});

	/** Runs a change; when it fails, shows the error beside the current state. */
	async function change(action: (organisationId: string) => Promise<TaskBoard>) {
		busy = true;
		error = null;
		try {
			await request(action);
		} catch (cause) {
			error = message(cause);
			refresh();
		} finally {
			busy = false;
		}
	}

	/**
	 * Saves through a form, which shows the error if saving fails. Closes the
	 * form only if no other form was opened while saving.
	 */
	async function saveFromForm(action: (organisationId: string) => Promise<TaskBoard>) {
		const savingFrom = editing;
		await request(action);
		if (editing === savingFrom) {
			editing = null;
		}
	}

	function remove(task: Task) {
		if (confirm(`Delete the task "${task.title}"?`)) {
			void change((organisationId) => deleteTask(organisationId, task.id));
		}
	}

	function describeDue(task: Task): string {
		if (task.due_on !== null) {
			return `Due ${formatDate(task.due_on)}`;
		}
		switch (task.due.kind) {
			case 'unscheduled':
				return 'Not scheduled';
			case 'campaign_day':
				return `Due on campaign day ${String(task.due.day)}`;
			case 'date':
				return `Due ${formatDate(task.due.on)}`;
		}
	}

	function describePlace(task: Task): string {
		const place = [task.brand_name, task.campaign_name].filter((name) => name !== null).join(' / ');
		const within = [task.phase_name, task.group_name].filter((name) => name !== null);
		return within.length === 0 ? place : `${place} (${within.join(', ')})`;
	}

	function stopEditing() {
		editing = null;
	}
</script>

{#snippet taskRow(task: Task)}
	<li class:done={task.done}>
		{#if editing?.kind === 'task' && editing.id === task.id && board}
			<TaskForm
				organisationId={params.organisation}
				{brands}
				{campaigns}
				members={board.members}
				{task}
				onsave={(input: TaskInput) =>
					saveFromForm((organisationId) => updateTask(organisationId, task.id, input))}
				oncancel={stopEditing}
			/>
		{:else}
			<div class="row">
				<input
					type="checkbox"
					checked={task.done}
					disabled={busy}
					aria-label={`${task.title} is done`}
					onchange={(event) => {
						const box = event.currentTarget;
						const done = box.checked;
						void change((organisationId) => setTaskDone(organisationId, task.id, done)).then(() => {
							// The browser ticked the box already; a failed change leaves the
							// task as it was, which the unchanged prop would not re-apply.
							if (error !== null) {
								box.checked = !done;
							}
						});
					}}
				/>
				<div class="details">
					<strong>{task.title}</strong>
					<div class="muted">
						{describeDue(task)}, {describePlace(task)}{task.assignee
							? `, ${task.assignee.email}`
							: ''}
					</div>
					{#if task.notes}
						<div class="notes">{task.notes}</div>
					{/if}
				</div>
				<div class="row-actions">
					<button
						type="button"
						class="link"
						onclick={() => {
							editing = { kind: 'task', id: task.id };
						}}>Edit</button
					>
					<button
						type="button"
						class="link"
						disabled={busy}
						onclick={() => {
							remove(task);
						}}>Delete</button
					>
				</div>
			</div>
		{/if}
	</li>
{/snippet}

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<h1>Tasks</h1>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if board}
		<section>
			<h2>Open</h2>
			{#if openTasks.length === 0}
				<p class="muted">Nothing to do.</p>
			{:else}
				<ul>
					{#each openTasks as task (task.id)}
						{@render taskRow(task)}
					{/each}
				</ul>
			{/if}
			{#if editing?.kind === 'new'}
				<TaskForm
					organisationId={params.organisation}
					{brands}
					{campaigns}
					members={board.members}
					onsave={(input: TaskInput) =>
						saveFromForm((organisationId) => createTask(organisationId, input))}
					oncancel={stopEditing}
				/>
			{:else if brands.length > 0}
				<button
					type="button"
					onclick={() => {
						editing = { kind: 'new' };
					}}>Add task</button
				>
			{:else if planLoaded}
				<p class="muted">Add a brand on the plan first; tasks belong to brands and campaigns.</p>
			{/if}
		</section>

		{#if doneTasks.length > 0}
			<section>
				<h2>Done</h2>
				<ul>
					{#each doneTasks as task (task.id)}
						{@render taskRow(task)}
					{/each}
				</ul>
			</section>
		{/if}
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
		margin-top: 1.5rem;
	}

	h2 {
		margin: 0 0 0.5rem;
		font-size: 1.25rem;
	}

	ul {
		list-style: none;
		padding: 0;
		margin: 0 0 1rem;
	}

	li {
		padding: 0.5rem 0;
		border-bottom: 1px solid var(--border);
	}

	li:last-child {
		border-bottom: none;
	}

	.row {
		display: flex;
		align-items: flex-start;
		gap: 0.75rem;
	}

	.row input[type='checkbox'] {
		margin-top: 0.25rem;
		width: 1.125rem;
		height: 1.125rem;
	}

	.details {
		flex: 1;
		min-width: 0;
	}

	li.done strong {
		text-decoration: line-through;
		color: var(--muted);
	}

	.notes {
		white-space: pre-wrap;
		margin-top: 0.25rem;
	}

	.row-actions {
		display: flex;
		gap: 0.75rem;
	}

	.error {
		color: var(--danger);
	}
</style>
