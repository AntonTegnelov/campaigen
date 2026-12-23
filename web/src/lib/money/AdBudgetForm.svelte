<script lang="ts">
	import type { AdBudgetChangeInput } from '#lib/api/generated/AdBudgetChangeInput.ts';
	import type { Money } from '#lib/api/generated/Money.ts';
	import { formatMoney, toMinorUnits } from '#lib/money.ts';

	interface Props {
		/** The budget a day the ad campaign has now. */
		current: Money;
		onsave: (input: AdBudgetChangeInput) => Promise<void>;
		oncancel: () => void;
	}

	let { current, onsave, oncancel }: Props = $props();

	let amount = $state('');
	let reason = $state('');
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const toMinor = toMinorUnits(amount, current.currency);
		if (toMinor === null || toMinor <= 0) {
			error = 'Enter the amount as a number above zero, such as 150 or 150.50.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({ to_minor: toMinor, reason });
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<label>
		New budget a day, in {current.currency}
		<input bind:value={amount} required inputmode="decimal" />
	</label>
	<label>
		Reason
		<input bind:value={reason} />
	</label>
	<p class="muted">
		It is {formatMoney(current)} a day now. The change waits in the inbox, and reaches Google Ads only
		when someone approves it there.
	</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>Propose</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
