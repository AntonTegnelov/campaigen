<script lang="ts">
	import type { CostCategory } from '#lib/api/generated/CostCategory.ts';
	import type { LedgerEntryInput } from '#lib/api/generated/LedgerEntryInput.ts';
	import type { Party } from '#lib/api/generated/Party.ts';
	import { type TargetOption, costCategories, toMinorUnits } from '#lib/money.ts';
	import { nonBlank } from '#lib/text.ts';

	interface Props {
		targets: TargetOption[];
		/** The contacts the money can have gone to. */
		parties: Party[];
		onsave: (input: LedgerEntryInput) => Promise<void>;
		oncancel: () => void;
	}

	let { targets, parties, onsave, oncancel }: Props = $props();

	let targetChoice = $state('');
	/** Today in the user's own time zone, as an ISO date. */
	function today(): string {
		const now = new Date();
		const pad = (value: number) => String(value).padStart(2, '0');
		return `${String(now.getFullYear())}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
	}

	let occurredOn = $state(today());
	let amount = $state('');
	let currency = $state('SEK');
	let counterparty = $state('');
	let partyId = $state('');
	let category: CostCategory = $state('creator_fees');
	let description = $state('');
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const amountMinor = toMinorUnits(amount, currency);
		const target = targets.find((option) => option.key === targetChoice)?.target;
		if (amountMinor === null || amountMinor === 0) {
			error = 'Enter the amount as a number other than zero, such as 1500 or -200.50.';
			return;
		}
		if (!target) {
			error = 'Choose what the money was spent on.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({
				target,
				occurred_on: occurredOn,
				amount: { amount_minor: amountMinor, currency },
				counterparty,
				party_id: partyId === '' ? null : partyId,
				category,
				description,
				corrects_entry_id: null
			});
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<label>
		Charged to
		<select bind:value={targetChoice} required>
			<option value="" disabled>Choose a brand, campaign or group</option>
			{#each targets as option (option.key)}
				<option value={option.key}>{option.label}</option>
			{/each}
		</select>
	</label>
	<div class="pair">
		<label>
			Date
			<input type="date" bind:value={occurredOn} required min="2000-01-01" max="2200-12-31" />
		</label>
		<label>
			Category
			<select bind:value={category}>
				{#each costCategories as option (option.value)}
					<option value={option.value}>{option.label}</option>
				{/each}
			</select>
		</label>
	</div>
	<div class="pair">
		<label>
			Amount (negative for money returned)
			<input bind:value={amount} required inputmode="decimal" />
		</label>
		<label>
			Currency
			<input bind:value={currency} required pattern={'[A-Z]{3}'} maxlength="3" />
		</label>
	</div>
	<div class="pair">
		{#if parties.length > 0}
			<label>
				Contact (optional)
				<select
					bind:value={partyId}
					onchange={() => {
						const chosen = parties.find((party) => party.id === partyId);
						if (chosen) {
							counterparty = chosen.name;
						}
					}}
				>
					<option value="">Not one of the contacts</option>
					{#each parties as party (party.id)}
						<option value={party.id}>{party.name}</option>
					{/each}
				</select>
			</label>
		{/if}
		<label>
			Paid to or received from
			<input
				bind:value={counterparty}
				required
				maxlength="200"
				pattern={nonBlank}
				oninput={() => {
					// A name typed by hand is no longer the chosen contact's.
					partyId = '';
				}}
			/>
		</label>
	</div>
	<label>
		Description
		<input bind:value={description} maxlength="2000" />
	</label>
	<p class="muted">Ledger entries cannot be edited later. A mistake is fixed with a correction.</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>Record</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
