<script lang="ts">
	import {
		linkAdCampaign,
		listAdBudgetChanges,
		listAdCampaigns,
		proposeAdBudget,
		unlinkAdCampaign
	} from '#lib/api/client.ts';
	import type { AdBudgetChange } from '#lib/api/generated/AdBudgetChange.ts';
	import type { AdBudgetChangeInput } from '#lib/api/generated/AdBudgetChangeInput.ts';
	import type { AdCampaignBudget } from '#lib/api/generated/AdCampaignBudget.ts';
	import type { AdCampaignLink } from '#lib/api/generated/AdCampaignLink.ts';
	import type { AdCampaignSummary } from '#lib/api/generated/AdCampaignSummary.ts';
	import { formatMoney, type TargetOption, targetKey } from '#lib/money.ts';
	import { formatDate } from '#lib/planning/timing.ts';
	import AdBudgetForm from './AdBudgetForm.svelte';
	import AdCampaignLinkForm from './AdCampaignLinkForm.svelte';

	interface Props {
		organisationId: string;
		targets: TargetOption[];
	}

	let { organisationId, targets }: Props = $props();

	let campaigns: AdCampaignSummary[] = $state([]);
	/** The budget changes that have not been made. */
	let changes: AdBudgetChange[] = $state([]);
	/** What is being edited, and of which ad campaign. */
	let editing: { kind: 'link' | 'budget'; id: string } | null = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);

	const targetLabels = $derived(new Map(targets.map((option) => [option.key, option.label])));

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	$effect(() => {
		const shown = organisationId;
		campaigns = [];
		changes = [];
		editing = null;
		error = null;
		Promise.all([listAdCampaigns(shown), listAdBudgetChanges(shown)]).then(
			([loaded, waiting]) => {
				if (shown === organisationId) {
					campaigns = loaded;
					changes = waiting;
				}
			},
			(cause: unknown) => {
				if (shown === organisationId) {
					error = message(cause);
				}
			}
		);
	});

	/** Saves through the form, which shows the error if saving fails. */
	async function link(campaign: AdCampaignSummary, input: AdCampaignLink) {
		campaigns = await linkAdCampaign(organisationId, campaign.id, input);
		editing = null;
	}

	async function proposeBudget(campaign: AdCampaignSummary, input: AdBudgetChangeInput) {
		changes = await proposeAdBudget(organisationId, campaign.id, input);
		editing = null;
	}

	function describeBudget(budget: AdCampaignBudget): string {
		switch (budget.kind) {
			case 'daily':
				return `Budget ${formatMoney(budget.amount)} a day`;
			case 'shared':
				return 'Its budget can be shared with other ad campaigns, so it is changed in Google Ads';
			case 'total':
				return 'Its budget is for its whole run, so it is changed in Google Ads';
		}
	}

	async function unlink(campaign: AdCampaignSummary) {
		if (!confirm(`Stop charging "${campaign.name}"? What is in the ledger stays there.`)) {
			return;
		}
		busy = true;
		error = null;
		try {
			campaigns = await unlinkAdCampaign(organisationId, campaign.id);
		} catch (cause) {
			error = message(cause);
		} finally {
			busy = false;
		}
	}
</script>

{#if error}
	<p class="error" role="alert">{error}</p>
{/if}
{#if campaigns.length > 0}
	<ul>
		{#each campaigns as campaign (campaign.id)}
			{@const waiting = changes.find((change) => change.ad_campaign_id === campaign.id)}
			<li>
				<div class="row">
					<div>
						<strong>{campaign.name}</strong>
						<span class="muted">{campaign.account}</span>
						<div class="muted">
							{#if campaign.link}
								Charged to {targetLabels.get(targetKey(campaign.link.target))} from {formatDate(
									campaign.link.charged_from
								)}{campaign.read_through
									? `, read up to ${formatDate(campaign.read_through)}`
									: ', not read yet'}
							{:else}
								Not charged to anything
							{/if}
						</div>
						{#if campaign.budget}
							<div class="muted">
								{describeBudget(campaign.budget)}{waiting
									? `; a change to ${formatMoney(waiting.to)} waits in the inbox`
									: ''}
							</div>
						{/if}
					</div>
					<div class="row-actions">
						{#if campaign.link && campaign.budget?.kind === 'daily' && !waiting}
							<button
								type="button"
								class="link"
								onclick={() => {
									editing = { kind: 'budget', id: campaign.id };
								}}>Propose budget</button
							>
						{/if}
						{#if targets.length > 0}
							<button
								type="button"
								class="link"
								onclick={() => {
									editing = { kind: 'link', id: campaign.id };
								}}>{campaign.link ? 'Change' : 'Charge to'}</button
							>
						{/if}
						{#if campaign.link}
							<button
								type="button"
								class="link"
								disabled={busy}
								onclick={() => {
									void unlink(campaign);
								}}>Stop</button
							>
						{/if}
					</div>
				</div>
				{#if editing?.id === campaign.id && editing.kind === 'link'}
					<AdCampaignLinkForm
						{targets}
						link={campaign.link}
						onsave={(input: AdCampaignLink) => link(campaign, input)}
						oncancel={() => {
							editing = null;
						}}
					/>
				{:else if editing?.id === campaign.id && campaign.budget?.kind === 'daily'}
					<AdBudgetForm
						current={campaign.budget.amount}
						onsave={(input: AdBudgetChangeInput) => proposeBudget(campaign, input)}
						oncancel={() => {
							editing = null;
						}}
					/>
				{/if}
			</li>
		{/each}
	</ul>
{:else if !error}
	<p class="muted">The ad campaigns of a connected account are listed here within a few minutes.</p>
{/if}

<style>
	ul {
		list-style: none;
		margin: 0.75rem 0 0;
		padding: 0;
	}

	li {
		border-top: 1px solid var(--border);
		padding: 0.625rem 0;
	}

	.row {
		display: flex;
		justify-content: space-between;
		gap: 1rem;
	}

	.row-actions {
		display: flex;
		gap: 0.75rem;
		align-items: flex-start;
	}

	.error {
		color: var(--danger);
	}
</style>
