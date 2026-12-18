<script lang="ts">
	import { untrack } from 'svelte';
	import type { Contract } from '#lib/api/generated/Contract.ts';
	import type { ContractInput } from '#lib/api/generated/ContractInput.ts';
	import type { ContractStatus } from '#lib/api/generated/ContractStatus.ts';
	import type { GroupOption } from '#lib/api/generated/GroupOption.ts';
	import type { PartyOption } from '#lib/api/generated/PartyOption.ts';
	import { contractStatuses } from '#lib/contracts.ts';
	import { toAmountText, toMinorUnits } from '#lib/money.ts';

	interface Props {
		parties: PartyOption[];
		groups: GroupOption[];
		/** The contract being edited; absent when adding a new one. */
		contract?: Contract;
		onsave: (input: ContractInput) => Promise<void>;
		oncancel: () => void;
	}

	let { parties, groups, contract, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => contract);

	let partyId = $state(start?.party_id ?? '');
	let groupId = $state(start?.group_id ?? '');
	let fee = $state(start ? toAmountText(start.fee) : '');
	let currency = $state(start?.fee.currency ?? 'SEK');
	let status: ContractStatus = $state(start?.status ?? 'draft');
	let terms = $state(start?.terms ?? '');
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const feeMinor = toMinorUnits(fee, currency);
		if (feeMinor === null || feeMinor < 0) {
			error = 'Enter the fee as a number of zero or more, such as 1500 or 200.50.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({
				party_id: partyId,
				group_id: groupId,
				fee: { amount_minor: feeMinor, currency },
				terms,
				status
			});
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<div class="pair">
		<label>
			With
			<select bind:value={partyId} required>
				<option value="" disabled>Choose a contact</option>
				{#each parties as party (party.id)}
					<option value={party.id}>{party.name}</option>
				{/each}
			</select>
		</label>
		<label>
			For the group
			<select bind:value={groupId} required>
				<option value="" disabled>Choose a group</option>
				{#each groups as group (group.id)}
					<option value={group.id}>{group.brand_name} / {group.campaign_name} / {group.name}</option
					>
				{/each}
			</select>
		</label>
	</div>
	<div class="pair">
		<label>
			Fee
			<input bind:value={fee} required inputmode="decimal" />
		</label>
		<label>
			Currency
			<input bind:value={currency} required pattern={'[A-Z]{3}'} maxlength="3" />
		</label>
		<label>
			Status
			<select bind:value={status}>
				{#each contractStatuses as option (option.value)}
					<option value={option.value}>{option.label}</option>
				{/each}
			</select>
		</label>
	</div>
	<label>
		Terms
		<textarea
			bind:value={terms}
			maxlength="2000"
			rows="3"
			placeholder="What was agreed, in your own words"></textarea>
	</label>
	<p class="muted">Only a signed contract counts as committed money on the budget.</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}
			>{contract ? 'Save' : 'Add contract'}</button
		>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
