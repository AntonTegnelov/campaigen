<script lang="ts">
	import { resolve } from '$app/paths';
	import { createParty, listParties, setPartyStage } from '#lib/api/client.ts';
	import type { Party } from '#lib/api/generated/Party.ts';
	import type { PartyInput } from '#lib/api/generated/PartyInput.ts';
	import type { PipelineStage } from '#lib/api/generated/PipelineStage.ts';
	import PartyForm from '#lib/contacts/PartyForm.svelte';
	import { describeIdentity, kindLabel, pipelineStages } from '#lib/contacts.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	let parties = $state<Party[] | null>(null);
	let adding = $state(false);
	let busy = $state(false);
	let error: string | null = $state(null);
	/** The id of the card being dragged to another stage. */
	let draggedId: string | null = $state(null);
	let latestRequest = 0;

	/** The organisation in the URL, if the user is a member of it. */
	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);
	const offPipeline = $derived(parties?.filter((party) => party.pipeline_stage === null) ?? []);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	/** Sends a request answering with the parties; only the newest answer is shown. */
	async function request(action: (organisationId: string) => Promise<Party[]>, isChange = true) {
		const number = ++latestRequest;
		const organisationId = params.organisation;
		const next = await action(organisationId);
		if (organisationId !== params.organisation) {
			return;
		}
		if (number === latestRequest) {
			parties = next;
		} else if (isChange) {
			// A newer request may have been answered from a snapshot taken before
			// this change committed; read again so the page shows both.
			refresh();
		}
	}

	function refresh() {
		request(listParties, false).catch((cause: unknown) => {
			error = message(cause);
		});
	}

	$effect(() => {
		if (organisation) {
			parties = null;
			adding = false;
			error = null;
			refresh();
		}
	});

	function partiesIn(stage: PipelineStage): Party[] {
		return parties?.filter((party) => party.pipeline_stage === stage) ?? [];
	}

	/** Moves a party; when that fails, shows the error beside the current state. */
	async function move(party: Party, stage: PipelineStage | null) {
		if (party.pipeline_stage === stage) {
			return;
		}
		busy = true;
		error = null;
		try {
			await request((organisationId) =>
				setPartyStage(organisationId, party.id, { pipeline_stage: stage })
			);
		} catch (cause) {
			error = message(cause);
			refresh();
		} finally {
			busy = false;
		}
	}

	function dropInto(stage: PipelineStage) {
		const party = parties?.find((candidate) => candidate.id === draggedId);
		draggedId = null;
		if (party && !busy) {
			void move(party, stage);
		}
	}

	/** Saves through the form, which shows the error if saving fails. */
	async function add(input: PartyInput) {
		const organisationId = params.organisation;
		await createParty(organisationId, input);
		adding = false;
		if (organisationId === params.organisation) {
			refresh();
		}
	}
</script>

{#snippet card(party: Party)}
	<li
		draggable="true"
		class:dragged={draggedId === party.id}
		ondragstart={(event) => {
			draggedId = party.id;
			// Some browsers only start a drag that carries data.
			event.dataTransfer?.setData('text/plain', party.id);
			if (event.dataTransfer) {
				event.dataTransfer.effectAllowed = 'move';
			}
		}}
		ondragend={() => {
			draggedId = null;
		}}
	>
		<a
			href={resolve('/o/[organisation]/contacts/[party]', {
				organisation: params.organisation,
				party: party.id
			})}>{party.name}</a
		>
		<div class="muted">
			{[kindLabel(party.kind), ...party.identities.map(describeIdentity)].join(', ')}
		</div>
		<select
			aria-label={`Pipeline stage of ${party.name}`}
			value={party.pipeline_stage ?? ''}
			disabled={busy}
			onchange={(event) => {
				const select = event.currentTarget;
				const chosen = select.value === '' ? null : (select.value as PipelineStage);
				void move(party, chosen).then(() => {
					// The browser shows the choice already; a failed move leaves the
					// party where it was, which the unchanged prop would not re-apply.
					if (error !== null) {
						select.value = party.pipeline_stage ?? '';
					}
				});
			}}
		>
			<option value="">Not in the pipeline</option>
			{#each pipelineStages as option (option.value)}
				<option value={option.value}>{option.label}</option>
			{/each}
		</select>
	</li>
{/snippet}

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<h1>Contacts</h1>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if parties}
		{#if adding}
			<PartyForm
				onsave={add}
				oncancel={() => {
					adding = false;
				}}
			/>
		{:else}
			<button
				type="button"
				onclick={() => {
					adding = true;
				}}>Add contact</button
			>
		{/if}

		<section>
			<h2>Pipeline</h2>
			<p class="muted">Drag a contact to another stage, or choose the stage on its card.</p>
			<div class="board">
				{#each pipelineStages as stage (stage.value)}
					{@const inStage = partiesIn(stage.value)}
					<div
						class="column"
						role="group"
						aria-label={stage.label}
						ondragover={(event) => {
							event.preventDefault();
						}}
						ondrop={(event) => {
							event.preventDefault();
							dropInto(stage.value);
						}}
					>
						<h3>{stage.label} <span class="muted">{inStage.length}</span></h3>
						<ul>
							{#each inStage as party (party.id)}
								{@render card(party)}
							{/each}
						</ul>
					</div>
				{/each}
			</div>
		</section>

		{#if offPipeline.length > 0}
			<section>
				<h2>Not in the pipeline</h2>
				<ul class="plain">
					{#each offPipeline as party (party.id)}
						{@render card(party)}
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

	h3 {
		margin: 0 0 0.5rem;
		font-size: 1rem;
	}

	.board {
		display: grid;
		grid-auto-flow: column;
		grid-auto-columns: minmax(8.5rem, 1fr);
		gap: 0.75rem;
		overflow-x: auto;
	}

	.column {
		background: var(--bg);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 0.75rem;
		min-height: 6rem;
	}

	ul {
		list-style: none;
		padding: 0;
		margin: 0;
		display: grid;
		gap: 0.5rem;
	}

	ul.plain {
		grid-template-columns: repeat(auto-fill, minmax(11rem, 1fr));
	}

	li {
		display: grid;
		gap: 0.375rem;
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.375rem;
		padding: 0.5rem;
		cursor: grab;
		overflow-wrap: anywhere;
	}

	li.dragged {
		opacity: 0.5;
	}

	li a {
		color: var(--text);
		font-weight: 600;
	}

	li select {
		width: 100%;
	}

	.error {
		color: var(--danger);
	}
</style>
