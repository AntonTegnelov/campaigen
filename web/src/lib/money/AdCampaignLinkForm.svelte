<script lang="ts">
	import { untrack } from 'svelte';
	import type { AdCampaignLink } from '#lib/api/generated/AdCampaignLink.ts';
	import { type TargetOption, targetKey } from '#lib/money.ts';
	import { isoDate, today } from '#lib/planning/calendar.ts';

	interface Props {
		targets: TargetOption[];
		link: AdCampaignLink | null;
		onsave: (input: AdCampaignLink) => Promise<void>;
		oncancel: () => void;
	}

	let { targets, link, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => ({ link, firstTarget: targets[0] }));

	let targetChoice = $state(start.link ? targetKey(start.link.target) : start.firstTarget.key);
	let chargedFrom = $state(start.link?.charged_from ?? isoDate(today()));
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const target = targets.find((option) => option.key === targetChoice)?.target;
		if (!target) {
			error = 'Choose what the cost is charged to.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({ target, charged_from: chargedFrom });
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<label>
		Charge to
		<select bind:value={targetChoice}>
			{#each targets as option (option.key)}
				<option value={option.key}>{option.label}</option>
			{/each}
		</select>
	</label>
	<label>
		From
		<input type="date" bind:value={chargedFrom} required />
	</label>
	<p class="muted">
		Choose a day after any ad spend already recorded by hand, so it is not counted twice. Days
		already read stay charged to what they were charged to.
	</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>Save</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
