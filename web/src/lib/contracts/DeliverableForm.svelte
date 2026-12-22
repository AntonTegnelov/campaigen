<script lang="ts">
	import { untrack } from 'svelte';
	import type { Deliverable } from '#lib/api/generated/Deliverable.ts';
	import type { DeliverableInput } from '#lib/api/generated/DeliverableInput.ts';
	import type { DeliverableStatus } from '#lib/api/generated/DeliverableStatus.ts';
	import type { Due } from '#lib/api/generated/Due.ts';
	import type { DeliverableKind } from '#lib/api/generated/DeliverableKind.ts';
	import { deliverableKinds, deliverableStatuses } from '#lib/contracts.ts';
	import { nonBlank } from '#lib/text.ts';

	interface Props {
		/** The deliverable being edited; absent when adding a new one. */
		deliverable?: Deliverable;
		onsave: (input: DeliverableInput) => Promise<void>;
		oncancel: () => void;
	}

	let { deliverable, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => deliverable);

	let description = $state(start?.description ?? '');
	let kind: DeliverableKind = $state(start?.kind ?? 'stream');
	let durationMinutes: number | null = $state(start?.duration_minutes ?? null);
	let dueKind: Due['kind'] = $state(start?.due.kind ?? 'unscheduled');
	let dueOn = $state(start?.due.kind === 'date' ? start.due.on : '');
	let dueDay: number | null = $state(start?.due.kind === 'campaign_day' ? start.due.day : null);
	let status: DeliverableStatus = $state(start?.status ?? 'pending');
	let evidence = $state(start?.evidence ?? '');
	let error: string | null = $state(null);
	let saving = $state(false);

	function due(): Due | null {
		switch (dueKind) {
			case 'unscheduled':
				return { kind: 'unscheduled' };
			case 'date':
				return dueOn === '' ? null : { kind: 'date', on: dueOn };
			case 'campaign_day':
				return dueDay !== null && Number.isInteger(dueDay) && dueDay >= 1 && dueDay <= 65535
					? { kind: 'campaign_day', day: dueDay }
					: null;
		}
	}

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const chosenDue = due();
		if (chosenDue === null) {
			error = 'Enter when it is due.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({
				description,
				kind,
				duration_minutes: durationMinutes,
				due: chosenDue,
				status,
				evidence
			});
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<div class="pair">
		<label>
			What
			<input
				bind:value={description}
				required
				maxlength="200"
				pattern={nonBlank}
				placeholder="For example: stream the demo"
			/>
		</label>
		<label>
			Kind
			<select bind:value={kind}>
				{#each deliverableKinds as option (option.value)}
					<option value={option.value}>{option.label}</option>
				{/each}
			</select>
		</label>
	</div>
	<div class="pair">
		<label>
			For how many minutes (optional)
			<input type="number" bind:value={durationMinutes} min="1" max="65535" step="1" />
		</label>
	</div>
	<div class="pair">
		<label>
			Due
			<select bind:value={dueKind}>
				<option value="unscheduled">No due date</option>
				<option value="date">On a date</option>
				<option value="campaign_day">On a campaign day</option>
			</select>
		</label>
		{#if dueKind === 'date'}
			<label>
				Date
				<input type="date" bind:value={dueOn} required min="2000-01-01" max="2200-12-31" />
			</label>
		{:else if dueKind === 'campaign_day'}
			<label>
				Campaign day
				<input type="number" bind:value={dueDay} required min="1" max="65535" />
			</label>
		{/if}
	</div>
	<label>
		Checked
		<select bind:value={status}>
			{#each deliverableStatuses as option (option.value)}
				<option value={option.value}>{option.label}</option>
			{/each}
		</select>
	</label>
	<label>
		Evidence
		<textarea
			bind:value={evidence}
			maxlength="2000"
			rows="2"
			placeholder="What shows it, such as a link to the VOD and where to look"></textarea>
	</label>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}
			>{deliverable ? 'Save' : 'Add deliverable'}</button
		>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
