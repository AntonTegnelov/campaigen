<script lang="ts">
	import type { AdBudgetChange } from '#lib/api/generated/AdBudgetChange.ts';
	import type { BudgetChangeStatus } from '#lib/api/generated/BudgetChangeStatus.ts';
	import { describeAuthor } from '#lib/contacts.ts';
	import { formatMoney } from '#lib/money.ts';

	interface Props {
		change: AdBudgetChange;
		busy: boolean;
		onapprove: () => void;
		ondelete: () => void;
	}

	let { change, busy, onapprove, ondelete }: Props = $props();

	const statusLabels: Record<BudgetChangeStatus, string> = {
		awaiting_approval: 'Budget change awaiting approval',
		applying: 'Being changed',
		failed: 'Budget not changed',
		unconfirmed: 'Budget change not confirmed'
	};
</script>

<div class="change">
	<span class="muted">
		{statusLabels[change.status]}: Google Ads account {change.account}, proposed by {describeAuthor(
			change.proposed_by
		)}
	</span>
	<div>
		<strong>{change.ad_campaign}</strong>: from {formatMoney(change.from)} to
		<strong>{formatMoney(change.to)}</strong> a day
	</div>
	{#if change.reason}
		<div>{change.reason}</div>
	{/if}
	{#if change.failure}
		<p class="error">{change.failure}</p>
	{/if}
	<div class="actions">
		{#if change.status !== 'applying'}
			<button type="button" class="primary" disabled={busy} onclick={onapprove}
				>{change.status === 'awaiting_approval' ? 'Approve' : 'Try again'}</button
			>
		{/if}
		<button type="button" disabled={busy} onclick={ondelete}>Delete</button>
	</div>
</div>

<style>
	.change {
		padding: 0.75rem 0;
		border-bottom: 1px solid var(--border);
	}

	.change:last-child {
		border-bottom: none;
	}

	.actions {
		display: flex;
		gap: 0.5rem;
		margin-top: 0.5rem;
	}

	.error {
		color: var(--danger);
	}
</style>
