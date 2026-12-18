<script lang="ts">
	import { untrack } from 'svelte';
	import type { Channel } from '#lib/api/generated/Channel.ts';
	import type { Party } from '#lib/api/generated/Party.ts';
	import type { PartyInput } from '#lib/api/generated/PartyInput.ts';
	import type { PartyKind } from '#lib/api/generated/PartyKind.ts';
	import type { PipelineStage } from '#lib/api/generated/PipelineStage.ts';
	import { channels, partyKinds, pipelineStages } from '#lib/contacts.ts';
	import { nonBlank } from '#lib/text.ts';

	interface Props {
		/** The party being edited; absent when adding a new one. */
		party?: Party;
		onsave: (input: PartyInput) => Promise<void>;
		oncancel: () => void;
	}

	let { party, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => party);

	let kind: PartyKind = $state(start?.kind ?? 'person');
	let name = $state(start?.name ?? '');
	let notes = $state(start?.notes ?? '');
	/** The empty choice keeps the party off the pipeline. */
	let stage: PipelineStage | '' = $state(start ? (start.pipeline_stage ?? '') : 'lead');
	let identities: { channel: Channel; handle: string }[] = $state(
		start?.identities.map((identity) => ({ ...identity })) ?? []
	);
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		error = null;
		try {
			await onsave({
				kind,
				name,
				notes,
				pipeline_stage: stage === '' ? null : stage,
				identities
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
			Name
			<input bind:value={name} required maxlength="200" pattern={nonBlank} />
		</label>
		<label>
			Kind
			<select bind:value={kind}>
				{#each partyKinds as option (option.value)}
					<option value={option.value}>{option.label}</option>
				{/each}
			</select>
		</label>
	</div>
	<label>
		Pipeline stage
		<select bind:value={stage}>
			<option value="">Not in the pipeline</option>
			{#each pipelineStages as option (option.value)}
				<option value={option.value}>{option.label}</option>
			{/each}
		</select>
	</label>
	<fieldset class="identities">
		<legend>Addresses and handles</legend>
		{#each identities as identity, index (index)}
			<div class="identity">
				<select bind:value={identity.channel} aria-label="Channel">
					{#each channels as option (option.value)}
						<option value={option.value}>{option.label}</option>
					{/each}
				</select>
				<input
					bind:value={identity.handle}
					required
					maxlength="200"
					pattern={nonBlank}
					aria-label="Address or handle"
				/>
				<button
					type="button"
					class="link"
					onclick={() => {
						identities.splice(index, 1);
					}}>Remove</button
				>
			</div>
		{/each}
		<button
			type="button"
			onclick={() => {
				identities.push({ channel: 'email', handle: '' });
			}}>Add address or handle</button
		>
	</fieldset>
	<label>
		Notes
		<textarea bind:value={notes} maxlength="2000" rows="3"></textarea>
	</label>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>{party ? 'Save' : 'Add contact'}</button
		>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>

<style>
	.identities {
		display: grid;
		gap: 0.5rem;
		justify-items: start;
	}

	.identity {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.5rem;
	}
</style>
