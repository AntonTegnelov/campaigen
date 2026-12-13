<script lang="ts">
	import { untrack } from 'svelte';
	import type { Phase } from '#lib/api/generated/Phase.ts';
	import type { PhaseInput } from '#lib/api/generated/PhaseInput.ts';
	import { nonBlank } from '#lib/text.ts';

	interface Props {
		/** The phase being edited; absent when adding a new one. */
		phase?: Phase;
		onsave: (input: PhaseInput) => Promise<void>;
		oncancel: () => void;
	}

	let { phase, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => phase);

	let name = $state(start?.name ?? '');
	let startDay: number | null = $state(start?.start_day ?? null);
	let lengthDays: number | null = $state(start?.length_days ?? null);
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		error = null;
		try {
			await onsave({ name, start_day: startDay, length_days: lengthDays });
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<label>
		Name
		<input bind:value={name} required maxlength="200" pattern={nonBlank} />
	</label>
	<div class="pair">
		<label>
			Starts on campaign day (optional)
			<input type="number" min="1" max="65535" bind:value={startDay} />
		</label>
		<label>
			Length in days (optional)
			<input type="number" min="1" max="65535" bind:value={lengthDays} />
		</label>
	</div>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>{phase ? 'Save' : 'Add phase'}</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
