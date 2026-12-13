<script lang="ts">
	import {
		createBrand,
		createCampaign,
		deleteBrand,
		deleteCampaign,
		listBrands,
		listCampaigns,
		updateBrand,
		updateCampaign
	} from '#lib/api/client.ts';
	import type { Brand } from '#lib/api/generated/Brand.ts';
	import type { Campaign } from '#lib/api/generated/Campaign.ts';
	import type { CampaignInput } from '#lib/api/generated/CampaignInput.ts';
	import type { Timing } from '#lib/api/generated/Timing.ts';
	import CampaignForm from '#lib/planning/CampaignForm.svelte';
	import { describeTiming } from '#lib/planning/timing.ts';
	import { session } from '#lib/session.svelte.ts';

	type Editing =
		| { kind: 'new-campaign'; brandId: string }
		| { kind: 'campaign'; id: string }
		| { kind: 'brand'; id: string }
		| null;

	const lanes: { kind: Timing['kind']; title: string }[] = [
		{ kind: 'dated', title: 'On the calendar' },
		{ kind: 'duration_only', title: 'Length known, no date yet' },
		{ kind: 'undated', title: 'Not scheduled yet' }
	];

	let brands: Brand[] = $state([]);
	let campaigns: Campaign[] = $state([]);
	let loaded = $state(false);
	let editing: Editing = $state(null);
	let newBrandName = $state('');
	let brandName = $state('');
	let error: string | null = $state(null);

	const organisation = $derived(
		session.me?.organisations.find(
			(candidate) => candidate.id === session.me?.active_organisation_id
		)
	);

	async function reload() {
		[brands, campaigns] = await Promise.all([listBrands(), listCampaigns()]);
		loaded = true;
	}

	/** Runs a change, then shows the fresh plan or the reason it failed. */
	async function change(action: () => Promise<unknown>) {
		error = null;
		try {
			await action();
			editing = null;
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		}
		await reload();
	}

	$effect(() => {
		if (organisation) {
			loaded = false;
			editing = null;
			error = null;
			reload().catch((cause: unknown) => {
				error = String(cause);
			});
		}
	});

	function campaignsIn(brandId: string, kind: Timing['kind']): Campaign[] {
		return campaigns.filter(
			(campaign) => campaign.brand_id === brandId && campaign.timing.kind === kind
		);
	}

	async function addCampaign(input: CampaignInput) {
		await createCampaign(input);
		editing = null;
		await reload();
	}

	function saveCampaign(id: string) {
		return async (input: CampaignInput) => {
			await updateCampaign(id, input);
			editing = null;
			await reload();
		};
	}

	function removeCampaign(campaign: Campaign) {
		if (confirm(`Delete the campaign "${campaign.name}"?`)) {
			void change(() => deleteCampaign(campaign.id));
		}
	}

	function removeBrand(brand: Brand) {
		if (confirm(`Delete the brand "${brand.name}"?`)) {
			void change(() => deleteBrand(brand.id));
		}
	}

	function startRenaming(brand: Brand) {
		brandName = brand.name;
		editing = { kind: 'brand', id: brand.id };
	}

	function onRename(event: SubmitEvent, brand: Brand) {
		event.preventDefault();
		void change(() => updateBrand(brand.id, { name: brandName }));
	}

	function onAddBrand(event: SubmitEvent) {
		event.preventDefault();
		void change(async () => {
			await createBrand({ name: newBrandName });
			newBrandName = '';
		});
	}
</script>

{#if organisation}
	<h1>{organisation.name}</h1>
{/if}

{#if error}
	<p class="error" role="alert">{error}</p>
{/if}

{#if loaded}
	{#if brands.length === 0}
		<p class="muted">
			No brands yet. A brand is something you market over time, such as a game or the studio itself.
			Campaigns are planned under it.
		</p>
	{/if}

	{#each brands as brand (brand.id)}
		<section class="brand">
			<div class="brand-heading">
				{#if editing?.kind === 'brand' && editing.id === brand.id}
					<form
						class="inline"
						onsubmit={(event) => {
							onRename(event, brand);
						}}
					>
						<input bind:value={brandName} required maxlength="200" aria-label="Brand name" />
						<button type="submit" class="primary">Save</button>
						<button
							type="button"
							onclick={() => {
								editing = null;
							}}>Cancel</button
						>
					</form>
				{:else}
					<h2>{brand.name}</h2>
					<button
						type="button"
						class="link"
						onclick={() => {
							startRenaming(brand);
						}}>Rename</button
					>
					<button
						type="button"
						class="link"
						onclick={() => {
							removeBrand(brand);
						}}>Delete</button
					>
				{/if}
			</div>

			{#each lanes as lane (lane.kind)}
				{@const laneCampaigns = campaignsIn(brand.id, lane.kind)}
				{#if laneCampaigns.length > 0}
					<h3>{lane.title}</h3>
					<ul>
						{#each laneCampaigns as campaign (campaign.id)}
							<li>
								{#if editing?.kind === 'campaign' && editing.id === campaign.id}
									<CampaignForm
										{brands}
										brandId={brand.id}
										{campaign}
										onsave={saveCampaign(campaign.id)}
										oncancel={() => {
											editing = null;
										}}
									/>
								{:else}
									<div class="campaign">
										<div>
											<strong>{campaign.name}</strong>
											<div class="muted">{describeTiming(campaign)}</div>
											{#if campaign.goal}
												<div>{campaign.goal}</div>
											{/if}
										</div>
										<div class="row-actions">
											<button
												type="button"
												class="link"
												onclick={() => {
													editing = { kind: 'campaign', id: campaign.id };
												}}>Edit</button
											>
											<button
												type="button"
												class="link"
												onclick={() => {
													removeCampaign(campaign);
												}}>Delete</button
											>
										</div>
									</div>
								{/if}
							</li>
						{/each}
					</ul>
				{/if}
			{/each}

			{#if editing?.kind === 'new-campaign' && editing.brandId === brand.id}
				<CampaignForm
					{brands}
					brandId={brand.id}
					onsave={addCampaign}
					oncancel={() => {
						editing = null;
					}}
				/>
			{:else}
				<button
					type="button"
					onclick={() => {
						editing = { kind: 'new-campaign', brandId: brand.id };
					}}>Add campaign</button
				>
			{/if}
		</section>
	{/each}

	<form class="inline add-brand" onsubmit={onAddBrand}>
		<input bind:value={newBrandName} required maxlength="200" placeholder="New brand" />
		<button type="submit">Add brand</button>
	</form>
{/if}

<style>
	h1 {
		margin-top: 0;
	}

	.brand {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 1rem;
		margin-bottom: 1rem;
	}

	.brand-heading {
		display: flex;
		margin-bottom: 0.5rem;
		align-items: baseline;
		gap: 0.75rem;
	}

	h2 {
		margin: 0;
		font-size: 1.25rem;
	}

	h3 {
		margin: 1rem 0 0.25rem;
		font-size: 0.875rem;
		font-weight: 600;
		color: var(--muted);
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

	.campaign {
		display: flex;
		justify-content: space-between;
		align-items: flex-start;
		gap: 1rem;
	}

	.row-actions {
		display: flex;
		gap: 0.75rem;
	}

	.inline {
		display: flex;
		flex-wrap: wrap;
		gap: 0.5rem;
	}

	.add-brand {
		margin-top: 1.5rem;
	}

	.error {
		color: var(--danger);
	}
</style>
