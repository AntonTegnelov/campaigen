<script lang="ts">
	import { untrack } from 'svelte';
	import type { BudgetLine } from '#lib/api/generated/BudgetLine.ts';
	import type { BudgetLineInput } from '#lib/api/generated/BudgetLineInput.ts';
	import { type TargetOption, targetKey, toAmountText, toMinorUnits } from '#lib/money.ts';
	import { nonBlank } from '#lib/text.ts';

	interface Props {
		targets: TargetOption[];
		/** The line being edited; absent when adding a new one. */
		line?: BudgetLine;
		onsave: (input: BudgetLineInput) => Promise<void>;
		oncancel: () => void;
	}

	let { targets, line, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => ({ line, firstTarget: targets[0] }));

	let targetChoice = $state(start.line ? targetKey(start.line.target) : start.firstTarget.key);
	let name = $state(start.line?.name ?? '');
	let currency = $state(start.line?.amount.currency ?? 'SEK');
	let amount = $state(start.line ? toAmountText(start.line.amount) : '');
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const amountMinor = toMinorUnits(amount, currency);
		const target = targets.find((option) => option.key === targetChoice)?.target;
		if (amountMinor === null || amountMinor < 0) {
			error = 'Enter the amount as a number of zero or more, such as 1500 or 1500.50.';
			return;
		}
		if (!target) {
			error = 'Choose what the money is for.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({ target, name, amount: { amount_minor: amountMinor, currency } });
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<label>
		For
		<select bind:value={targetChoice}>
			{#each targets as option (option.key)}
				<option value={option.key}>{option.label}</option>
			{/each}
		</select>
	</label>
	<label>
		Name
		<input
			bind:value={name}
			required
			maxlength="200"
			pattern={nonBlank}
			placeholder="Creator fees"
		/>
	</label>
	<div class="pair">
		<label>
			Amount
			<input bind:value={amount} required inputmode="decimal" />
		</label>
		<label>
			Currency
			<input bind:value={currency} required pattern={'[A-Z]{3}'} maxlength="3" />
		</label>
	</div>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>{line ? 'Save' : 'Add line'}</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
