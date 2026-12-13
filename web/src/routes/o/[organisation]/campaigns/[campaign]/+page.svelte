<script lang="ts">
	import { resolve } from '$app/paths';
	import {
		createGroup,
		createPhase,
		deleteGroup,
		deletePhase,
		getCampaign,
		reorderPhases,
		updateGroup,
		updatePhase
	} from '#lib/api/client.ts';
	import type { CampaignDetail } from '#lib/api/generated/CampaignDetail.ts';
	import type { Group } from '#lib/api/generated/Group.ts';
	import type { GroupInput } from '#lib/api/generated/GroupInput.ts';
	import type { Phase } from '#lib/api/generated/Phase.ts';
	import type { PhaseInput } from '#lib/api/generated/PhaseInput.ts';
	import GroupForm from '#lib/planning/GroupForm.svelte';
	import PhaseForm from '#lib/planning/PhaseForm.svelte';
	import { describePhase, describeTiming } from '#lib/planning/timing.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	type Editing =
		| { kind: 'new-phase' }
		| { kind: 'phase'; id: string }
		| { kind: 'new-group' }
		| { kind: 'group'; id: string }
		| null;

	let detail: CampaignDetail | null = $state(null);
	let editing: Editing = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);
	let latestLoad = 0;

	/** The organisation in the URL, if the user is a member of it. */
	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	/** Shows a campaign detail, unless the page has moved to another campaign. */
	function show(next: CampaignDetail) {
		if (next.campaign.id === params.campaign) {
			detail = next;
		}
	}

	$effect(() => {
		if (organisation) {
			const load = ++latestLoad;
			detail = null;
			editing = null;
			error = null;
			getCampaign(organisation.id, params.campaign).then(
				(next) => {
					if (load === latestLoad) {
						show(next);
					}
				},
				(cause: unknown) => {
					if (load === latestLoad) {
						error = message(cause);
					}
				}
			);
		}
	});

	/** Runs a change that answers with the fresh campaign detail. */
	async function change(action: (organisationId: string) => Promise<CampaignDetail>) {
		busy = true;
		error = null;
		try {
			show(await action(params.organisation));
			editing = null;
		} catch (cause) {
			error = message(cause);
		} finally {
			busy = false;
		}
	}

	/** Saves through a form, which shows the error if saving fails. */
	async function saveFromForm(action: (organisationId: string) => Promise<CampaignDetail>) {
		show(await action(params.organisation));
		editing = null;
	}

	function move(phases: Phase[], index: number, offset: -1 | 1) {
		const ids = phases.map((phase) => phase.id);
		[ids[index], ids[index + offset]] = [ids[index + offset], ids[index]];
		void change((organisationId) => reorderPhases(organisationId, params.campaign, ids));
	}

	function removePhase(phase: Phase) {
		if (confirm(`Delete the phase "${phase.name}"?`)) {
			void change((organisationId) => deletePhase(organisationId, phase.id));
		}
	}

	function removeGroup(group: Group) {
		if (confirm(`Delete the group "${group.name}"?`)) {
			void change((organisationId) => deleteGroup(organisationId, group.id));
		}
	}

	function stopEditing() {
		editing = null;
	}
</script>

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<a class="back" href={resolve('/o/[organisation]', { organisation: params.organisation })}
		>Back to the plan</a
	>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if detail}
		{@const campaign = detail.campaign}
		{@const phases = detail.phases}
		<h1>{campaign.name}</h1>
		<p class="muted">{describeTiming(campaign)}</p>
		{#if campaign.goal}
			<p class="goal">{campaign.goal}</p>
		{/if}

		<section>
			<h2>Phases</h2>
			<p class="muted">
				The campaign's stretches of time, such as outreach, announcement and launch week. Place a
				phase by its first campaign day and its length; phases may overlap.
			</p>
			{#if phases.length > 0}
				<ol>
					{#each phases as phase, index (phase.id)}
						<li>
							{#if editing?.kind === 'phase' && editing.id === phase.id}
								<PhaseForm
									{phase}
									onsave={(input: PhaseInput) =>
										saveFromForm((organisationId) => updatePhase(organisationId, phase.id, input))}
									oncancel={stopEditing}
								/>
							{:else}
								<div class="row">
									<div>
										<strong>{phase.name}</strong>
										<div class="muted">{describePhase(phase)}</div>
									</div>
									<div class="row-actions">
										<button
											type="button"
											class="link"
											disabled={busy || index === 0}
											aria-label={`Move ${phase.name} earlier`}
											onclick={() => {
												move(phases, index, -1);
											}}>Earlier</button
										>
										<button
											type="button"
											class="link"
											disabled={busy || index === phases.length - 1}
											aria-label={`Move ${phase.name} later`}
											onclick={() => {
												move(phases, index, 1);
											}}>Later</button
										>
										<button
											type="button"
											class="link"
											onclick={() => {
												editing = { kind: 'phase', id: phase.id };
											}}>Edit</button
										>
										<button
											type="button"
											class="link"
											disabled={busy}
											onclick={() => {
												removePhase(phase);
											}}>Delete</button
										>
									</div>
								</div>
							{/if}
						</li>
					{/each}
				</ol>
			{/if}
			{#if editing?.kind === 'new-phase'}
				<PhaseForm
					onsave={(input: PhaseInput) =>
						saveFromForm((organisationId) => createPhase(organisationId, params.campaign, input))}
					oncancel={stopEditing}
				/>
			{:else}
				<button
					type="button"
					onclick={() => {
						editing = { kind: 'new-phase' };
					}}>Add phase</button
				>
			{/if}
		</section>

		<section>
			<h2>Groups</h2>
			<p class="muted">
				Who the campaign works with, each group on its own terms: for example many small streamers
				on one fee, or one large streamer on separate terms.
			</p>
			{#if detail.groups.length > 0}
				<ul>
					{#each detail.groups as group (group.id)}
						<li>
							{#if editing?.kind === 'group' && editing.id === group.id}
								<GroupForm
									{group}
									onsave={(input: GroupInput) =>
										saveFromForm((organisationId) => updateGroup(organisationId, group.id, input))}
									oncancel={stopEditing}
								/>
							{:else}
								<div class="row">
									<div>
										<strong>{group.name}</strong>
										{#if group.criteria}
											<div class="criteria">{group.criteria}</div>
										{/if}
									</div>
									<div class="row-actions">
										<button
											type="button"
											class="link"
											onclick={() => {
												editing = { kind: 'group', id: group.id };
											}}>Edit</button
										>
										<button
											type="button"
											class="link"
											disabled={busy}
											onclick={() => {
												removeGroup(group);
											}}>Delete</button
										>
									</div>
								</div>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
			{#if editing?.kind === 'new-group'}
				<GroupForm
					onsave={(input: GroupInput) =>
						saveFromForm((organisationId) => createGroup(organisationId, params.campaign, input))}
					oncancel={stopEditing}
				/>
			{:else}
				<button
					type="button"
					onclick={() => {
						editing = { kind: 'new-group' };
					}}>Add group</button
				>
			{/if}
		</section>
	{/if}
{/if}

<style>
	.back {
		color: var(--muted);
	}

	h1 {
		margin: 0.75rem 0 0;
	}

	h1 + .muted {
		margin-top: 0.25rem;
	}

	.goal {
		white-space: pre-line;
	}

	section {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 1rem;
		margin-top: 1.5rem;
	}

	h2 {
		margin: 0;
		font-size: 1.25rem;
	}

	section > .muted {
		margin-top: 0.25rem;
	}

	ol,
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
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: flex-start;
		gap: 0.25rem 1rem;
	}

	/* Actions move under the text when the row is too narrow for both. */
	.row > :first-child {
		flex: 1 1 14rem;
	}

	.row-actions {
		display: flex;
		flex-wrap: wrap;
		justify-content: flex-end;
		gap: 0.75rem;
	}

	.criteria {
		white-space: pre-line;
	}

	.error {
		color: var(--danger);
	}
</style>
