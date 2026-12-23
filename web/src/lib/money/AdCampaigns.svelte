<script lang="ts">
	import { linkAdCampaign, listAdCampaigns, unlinkAdCampaign } from '#lib/api/client.ts';
	import type { AdCampaignLink } from '#lib/api/generated/AdCampaignLink.ts';
	import type { AdCampaignSummary } from '#lib/api/generated/AdCampaignSummary.ts';
	import { type TargetOption, targetKey } from '#lib/money.ts';
	import { formatDate } from '#lib/planning/timing.ts';
	import AdCampaignLinkForm from './AdCampaignLinkForm.svelte';

	interface Props {
		organisationId: string;
		targets: TargetOption[];
	}

	let { organisationId, targets }: Props = $props();

	let campaigns: AdCampaignSummary[] = $state([]);
	/** The ad campaign whose link is being edited. */
	let editing: string | null = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);

	const targetLabels = $derived(new Map(targets.map((option) => [option.key, option.label])));

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	$effect(() => {
		const shown = organisationId;
		campaigns = [];
		editing = null;
		error = null;
		listAdCampaigns(shown).then(
			(loaded) => {
				if (shown === organisationId) {
					campaigns = loaded;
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
					</div>
					<div class="row-actions">
						{#if targets.length > 0 && editing !== campaign.id}
							<button
								type="button"
								class="link"
								onclick={() => {
									editing = campaign.id;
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
				{#if editing === campaign.id}
					<AdCampaignLinkForm
						{targets}
						link={campaign.link}
						onsave={(input: AdCampaignLink) => link(campaign, input)}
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
