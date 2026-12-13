<script lang="ts">
	import { untrack } from 'svelte';
	import type { Brand } from '#lib/api/generated/Brand.ts';
	import type { Campaign } from '#lib/api/generated/Campaign.ts';
	import type { CampaignInput } from '#lib/api/generated/CampaignInput.ts';
	import type { Timing } from '#lib/api/generated/Timing.ts';
	import { nonBlank } from '#lib/text.ts';

	interface Props {
		brands: Brand[];
		brandId: string;
		/** The campaign being edited; absent when adding a new one. */
		campaign?: Campaign;
		onsave: (input: CampaignInput) => Promise<void>;
		oncancel: () => void;
	}

	let { brands, brandId, campaign, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => ({ campaign, brandId }));
	const initial = start.campaign?.timing ?? { kind: 'undated' };

	let name = $state(start.campaign?.name ?? '');
	let goal = $state(start.campaign?.goal ?? '');
	let selectedBrandId = $state(start.brandId);
	let kind: Timing['kind'] = $state(initial.kind);
	let startsOn = $state(initial.kind === 'dated' ? initial.starts_on : '');
	let durationDays: number | null = $state(
		initial.kind === 'undated' ? null : initial.duration_days
	);
	let error: string | null = $state(null);
	let saving = $state(false);

	function timing(): Timing {
		switch (kind) {
			case 'dated':
				return { kind, starts_on: startsOn, duration_days: durationDays };
			case 'duration_only':
				return { kind, duration_days: durationDays ?? 0 };
			case 'undated':
				return { kind };
		}
	}

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		error = null;
		try {
			await onsave({ brand_id: selectedBrandId, name, goal, timing: timing() });
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form {onsubmit}>
	<label>
		Name
		<input bind:value={name} required maxlength="200" pattern={nonBlank} />
	</label>
	<label>
		Goal
		<input bind:value={goal} maxlength="2000" placeholder="What the campaign is for" />
	</label>
	{#if campaign && brands.length > 1}
		<label>
			Brand
			<select bind:value={selectedBrandId}>
				{#each brands as brand (brand.id)}
					<option value={brand.id}>{brand.name}</option>
				{/each}
			</select>
		</label>
	{/if}
	<fieldset>
		<legend>When</legend>
		<label class="choice"><input type="radio" bind:group={kind} value="dated" /> Date set</label>
		<label class="choice">
			<input type="radio" bind:group={kind} value="duration_only" /> Only the length is known
		</label>
		<label class="choice"
			><input type="radio" bind:group={kind} value="undated" /> Not known yet</label
		>
	</fieldset>
	{#if kind === 'dated'}
		<label>
			First day
			<input type="date" bind:value={startsOn} required min="2000-01-01" max="2200-12-31" />
		</label>
	{/if}
	{#if kind !== 'undated'}
		<label>
			Length in days{kind === 'dated' ? ' (optional)' : ''}
			<input
				type="number"
				min="1"
				max="65535"
				bind:value={durationDays}
				required={kind === 'duration_only'}
			/>
		</label>
	{/if}
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>
			{campaign ? 'Save' : 'Add campaign'}
		</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>

<style>
	form {
		display: grid;
		gap: 0.75rem;
		padding: 1rem;
		background: var(--bg);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
	}

	label {
		display: grid;
		gap: 0.25rem;
	}

	fieldset {
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem 1rem;
		border: none;
		padding: 0;
		margin: 0;
	}

	legend {
		padding: 0;
		margin-bottom: 0.25rem;
	}

	.choice {
		display: flex;
		align-items: center;
		gap: 0.375rem;
	}

	.actions {
		display: flex;
		gap: 0.5rem;
	}

	.error {
		color: var(--danger);
		margin: 0;
	}
</style>
