<script lang="ts">
	import type { DueChoice } from './timing.ts';

	interface Props {
		label: string;
		choice: DueChoice;
		/** Whether it belongs to a campaign, whose days can be chosen. */
		inCampaign: boolean;
	}

	let { label, choice = $bindable(), inCampaign }: Props = $props();
</script>

<label>
	{label}
	<select bind:value={choice.kind}>
		<option value="unscheduled">Not scheduled</option>
		<option value="date">On a date</option>
		{#if inCampaign}
			<option value="campaign_day">On a campaign day</option>
		{/if}
	</select>
</label>
{#if choice.kind === 'date'}
	<label>
		Date
		<input type="date" bind:value={choice.on} required min="2000-01-01" max="2200-12-31" />
	</label>
{:else if choice.kind === 'campaign_day'}
	<label>
		Campaign day
		<input type="number" bind:value={choice.day} required min="1" max="65535" />
	</label>
{/if}
