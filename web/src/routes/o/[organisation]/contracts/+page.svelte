<script lang="ts">
	import { resolve } from '$app/paths';
	import {
		addDeliverable,
		createContract,
		deleteContract,
		deleteDeliverable,
		getContracts,
		updateContract,
		updateDeliverable
	} from '#lib/api/client.ts';
	import type { Contract } from '#lib/api/generated/Contract.ts';
	import type { ContractBoard } from '#lib/api/generated/ContractBoard.ts';
	import type { ContractInput } from '#lib/api/generated/ContractInput.ts';
	import type { Deliverable } from '#lib/api/generated/Deliverable.ts';
	import type { DeliverableInput } from '#lib/api/generated/DeliverableInput.ts';
	import ContractForm from '#lib/contracts/ContractForm.svelte';
	import DeliverableForm from '#lib/contracts/DeliverableForm.svelte';
	import {
		contractStatusLabel,
		deliverableStatusLabel,
		describeDeliverable
	} from '#lib/contracts.ts';
	import { formatMoney } from '#lib/money.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	type Editing =
		| { kind: 'new-contract' }
		| { kind: 'contract'; id: string }
		| { kind: 'new-deliverable'; contractId: string }
		| { kind: 'deliverable'; id: string }
		| null;

	let board = $state<ContractBoard | null>(null);
	let editing: Editing = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);
	let latestRequest = 0;

	/** The organisation in the URL, if the user is a member of it. */
	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	/** Sends a request answering with the board; only the newest answer is shown. */
	async function request(
		action: (organisationId: string) => Promise<ContractBoard>,
		isChange = true
	) {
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
		request(getContracts, false).catch((cause: unknown) => {
			error = message(cause);
		});
	}

	$effect(() => {
		if (organisation) {
			board = null;
			editing = null;
			error = null;
			refresh();
		}
	});

	/** Runs a change; when it fails, shows the error beside the current state. */
	async function change(action: (organisationId: string) => Promise<ContractBoard>) {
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
	async function saveFromForm(action: (organisationId: string) => Promise<ContractBoard>) {
		const savingFrom = editing;
		await request(action);
		if (editing === savingFrom) {
			editing = null;
		}
	}

	function removeContract(contract: Contract) {
		if (confirm(`Delete the contract with ${contract.party_name} and its deliverables?`)) {
			void change((organisationId) => deleteContract(organisationId, contract.id));
		}
	}

	function removeDeliverable(deliverable: Deliverable) {
		if (confirm(`Delete the deliverable "${deliverable.description}"?`)) {
			void change((organisationId) => deleteDeliverable(organisationId, deliverable.id));
		}
	}

	function stopEditing() {
		editing = null;
	}
</script>

{#snippet deliverableRow(deliverable: Deliverable)}
	<li>
		{#if editing?.kind === 'deliverable' && editing.id === deliverable.id}
			<DeliverableForm
				{deliverable}
				onsave={(input: DeliverableInput) =>
					saveFromForm((organisationId) =>
						updateDeliverable(organisationId, deliverable.id, input)
					)}
				oncancel={stopEditing}
			/>
		{:else}
			<div class="row">
				<div class="details">
					<strong>{deliverable.description}</strong>
					<span class="status" class:verified={deliverable.status === 'verified'}
						>{deliverableStatusLabel(deliverable.status)}</span
					>
					<div class="muted">{describeDeliverable(deliverable)}</div>
					{#if deliverable.evidence}
						<div class="text">{deliverable.evidence}</div>
					{/if}
				</div>
				<div class="row-actions">
					<button
						type="button"
						class="link"
						onclick={() => {
							editing = { kind: 'deliverable', id: deliverable.id };
						}}>Edit</button
					>
					<button
						type="button"
						class="link"
						disabled={busy}
						onclick={() => {
							removeDeliverable(deliverable);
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
	<h1>Contracts</h1>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if board}
		{@const shown = board}
		{#if editing?.kind === 'new-contract'}
			<ContractForm
				parties={shown.parties}
				groups={shown.groups}
				onsave={(input: ContractInput) =>
					saveFromForm((organisationId) => createContract(organisationId, input))}
				oncancel={stopEditing}
			/>
		{:else if shown.parties.length > 0 && shown.groups.length > 0}
			<button
				type="button"
				onclick={() => {
					editing = { kind: 'new-contract' };
				}}>Add contract</button
			>
		{:else}
			<p class="muted">
				A contract is made with a contact for a group of a campaign. Add a contact and a group
				first.
			</p>
		{/if}

		{#if shown.contracts.length === 0}
			<p class="muted">No contracts yet.</p>
		{/if}

		{#each shown.contracts as contract (contract.id)}
			<section>
				{#if editing?.kind === 'contract' && editing.id === contract.id}
					<ContractForm
						parties={shown.parties}
						groups={shown.groups}
						{contract}
						onsave={(input: ContractInput) =>
							saveFromForm((organisationId) => updateContract(organisationId, contract.id, input))}
						oncancel={stopEditing}
					/>
				{:else}
					<div class="row">
						<div class="details">
							<h2>
								<a
									href={resolve('/o/[organisation]/contacts/[party]', {
										organisation: params.organisation,
										party: contract.party_id
									})}>{contract.party_name}</a
								>
								<span class="status" class:verified={contract.status === 'signed'}
									>{contractStatusLabel(contract.status)}</span
								>
							</h2>
							<div class="muted">
								{contract.brand_name} / {contract.campaign_name} / {contract.group_name},
								{formatMoney(contract.fee)}
							</div>
							{#if contract.terms}
								<div class="text">{contract.terms}</div>
							{/if}
						</div>
						<div class="row-actions">
							<button
								type="button"
								class="link"
								onclick={() => {
									editing = { kind: 'contract', id: contract.id };
								}}>Edit</button
							>
							<button
								type="button"
								class="link"
								disabled={busy}
								onclick={() => {
									removeContract(contract);
								}}>Delete</button
							>
						</div>
					</div>
				{/if}

				<h3>Deliverables</h3>
				{#if contract.deliverables.length > 0}
					<ul>
						{#each contract.deliverables as deliverable (deliverable.id)}
							{@render deliverableRow(deliverable)}
						{/each}
					</ul>
				{/if}
				{#if editing?.kind === 'new-deliverable' && editing.contractId === contract.id}
					<DeliverableForm
						onsave={(input: DeliverableInput) =>
							saveFromForm((organisationId) => addDeliverable(organisationId, contract.id, input))}
						oncancel={stopEditing}
					/>
				{:else}
					<button
						type="button"
						onclick={() => {
							editing = { kind: 'new-deliverable', contractId: contract.id };
						}}>Add deliverable</button
					>
				{/if}
			</section>
		{/each}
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
		margin: 0;
		font-size: 1.25rem;
	}

	h2 a {
		color: var(--text);
	}

	h3 {
		margin: 1rem 0 0.5rem;
		font-size: 1rem;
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

	.details {
		flex: 1;
		min-width: 0;
	}

	.status {
		font-size: 0.875rem;
		font-weight: 400;
		color: var(--muted);
		border: 1px solid var(--border);
		border-radius: 1rem;
		padding: 0 0.5rem;
		margin-left: 0.375rem;
		white-space: nowrap;
	}

	.status.verified {
		color: var(--accent);
		border-color: var(--accent);
	}

	.text {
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
