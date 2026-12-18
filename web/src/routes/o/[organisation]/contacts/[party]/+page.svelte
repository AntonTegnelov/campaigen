<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import {
		ApiError,
		deleteParty,
		getContractsOfParty,
		getParty,
		updateParty
	} from '#lib/api/client.ts';
	import type { Contract } from '#lib/api/generated/Contract.ts';
	import type { Party } from '#lib/api/generated/Party.ts';
	import type { PartyInput } from '#lib/api/generated/PartyInput.ts';
	import PartyForm from '#lib/contacts/PartyForm.svelte';
	import { describeIdentity, kindLabel, pipelineStages } from '#lib/contacts.ts';
	import {
		contractStatusLabel,
		deliverableStatusLabel,
		describeDeliverable
	} from '#lib/contracts.ts';
	import { formatMoney } from '#lib/money.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	let party = $state<Party | null>(null);
	let contracts: Contract[] = $state([]);
	let missing = $state(false);
	let editing = $state(false);
	let busy = $state(false);
	let error: string | null = $state(null);

	/** The organisation in the URL, if the user is a member of it. */
	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);
	const stageLabel = $derived(
		pipelineStages.find((stage) => stage.value === party?.pipeline_stage)?.label ??
			'Not in the pipeline'
	);
	const contactsPage = $derived(
		resolve('/o/[organisation]/contacts', { organisation: params.organisation })
	);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	$effect(() => {
		if (organisation) {
			const organisationId = organisation.id;
			const partyId = params.party;
			party = null;
			contracts = [];
			missing = false;
			editing = false;
			error = null;
			Promise.all([getParty(organisationId, partyId), getContractsOfParty(organisationId, partyId)])
				.then(([loadedParty, loadedContracts]) => {
					if (organisationId === params.organisation && partyId === params.party) {
						party = loadedParty;
						contracts = loadedContracts;
					}
				})
				.catch((cause: unknown) => {
					if (organisationId !== params.organisation || partyId !== params.party) {
						return;
					}
					if (cause instanceof ApiError && cause.status === 404) {
						missing = true;
					} else {
						error = message(cause);
					}
				});
		}
	});

	/** Saves through the form, which shows the error if saving fails. */
	async function save(input: PartyInput) {
		const organisationId = params.organisation;
		const partyId = params.party;
		const saved = await updateParty(organisationId, partyId, input);
		if (organisationId === params.organisation && partyId === params.party) {
			party = saved;
			editing = false;
		}
	}

	async function remove(shown: Party) {
		if (!confirm(`Delete the contact "${shown.name}"?`)) {
			return;
		}
		busy = true;
		error = null;
		try {
			await deleteParty(params.organisation, shown.id);
			await goto(contactsPage);
		} catch (cause) {
			error = message(cause);
		} finally {
			busy = false;
		}
	}
</script>

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<p><a href={contactsPage}>All contacts</a></p>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if missing}
		<p class="muted">This contact does not exist.</p>
	{:else if party}
		{@const shown = party}
		<h1>{shown.name}</h1>
		<section>
			{#if editing}
				<PartyForm
					party={shown}
					onsave={save}
					oncancel={() => {
						editing = false;
					}}
				/>
			{:else}
				<p class="muted">{kindLabel(shown.kind)}, {stageLabel}</p>
				{#if shown.identities.length > 0}
					<ul>
						{#each shown.identities as identity, index (index)}
							<li>{describeIdentity(identity)}</li>
						{/each}
					</ul>
				{/if}
				{#if shown.notes}
					<p class="notes">{shown.notes}</p>
				{/if}
				<div class="actions">
					<button
						type="button"
						onclick={() => {
							editing = true;
						}}>Edit</button
					>
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							void remove(shown);
						}}>Delete</button
					>
				</div>
			{/if}
		</section>

		<section>
			<h2>Contracts</h2>
			{#each contracts as contract (contract.id)}
				<div class="contract">
					<strong>{contract.brand_name} / {contract.campaign_name} / {contract.group_name}</strong>
					<div class="muted">
						{contractStatusLabel(contract.status)}, {formatMoney(contract.fee)}
					</div>
					{#if contract.deliverables.length > 0}
						<ul>
							{#each contract.deliverables as deliverable (deliverable.id)}
								<li>
									{deliverable.description}
									<span class="muted"
										>({deliverableStatusLabel(deliverable.status)}, {describeDeliverable(
											deliverable
										)})</span
									>
								</li>
							{/each}
						</ul>
					{/if}
				</div>
			{:else}
				<p class="muted">No contracts with this contact.</p>
			{/each}
			<p>
				<a href={resolve('/o/[organisation]/contracts', { organisation: params.organisation })}
					>Add and change contracts</a
				>
			</p>
		</section>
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
		margin: 0 0 0.5rem;
		font-size: 1.25rem;
	}

	.contract {
		padding: 0.5rem 0;
		border-bottom: 1px solid var(--border);
	}

	ul {
		padding-left: 1.25rem;
		margin: 0.5rem 0;
	}

	.notes {
		white-space: pre-wrap;
	}

	.actions {
		display: flex;
		gap: 0.5rem;
	}

	.error {
		color: var(--danger);
	}
</style>
