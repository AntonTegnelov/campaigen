<script lang="ts">
	import { untrack } from 'svelte';
	import type { Group } from '#lib/api/generated/Group.ts';
	import type { GroupInput } from '#lib/api/generated/GroupInput.ts';
	import { nonBlank } from '#lib/text.ts';

	interface Props {
		/** The group being edited; absent when adding a new one. */
		group?: Group;
		onsave: (input: GroupInput) => Promise<void>;
		oncancel: () => void;
	}

	let { group, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => group);

	let name = $state(start?.name ?? '');
	let criteria = $state(start?.criteria ?? '');
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		error = null;
		try {
			await onsave({ name, criteria });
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
	<label>
		Who belongs in it
		<textarea
			bind:value={criteria}
			maxlength="2000"
			rows="3"
			placeholder="For example: Twitch streamers with 50 to 500 viewers who play roguelikes"
		></textarea>
	</label>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>{group ? 'Save' : 'Add group'}</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
