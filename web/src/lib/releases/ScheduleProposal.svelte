<script lang="ts">
	import { proposeSchedule } from '#lib/api/client.ts';
	import type { Placement } from '#lib/api/generated/Placement.ts';
	import type { ProposedPlacement } from '#lib/api/generated/ProposedPlacement.ts';
	import type { ScheduleProposal } from '#lib/api/generated/ScheduleProposal.ts';
	import { whenPlaced, whenReleased } from './when.ts';
	import { platformNames } from './platforms.ts';

	interface Props {
		organisationId: string;
		campaignId: string;
		/** Whether it is proposed because the campaign's first day changed. */
		isOutdated: boolean;
		ontake: (placements: Placement[]) => Promise<void>;
		onclose: () => void;
	}

	let { organisationId, campaignId, isOutdated, ontake, onclose }: Props = $props();

	let proposal: ScheduleProposal | null = $state(null);
	/** The releases a member leaves where they are. */
	let left: string[] = $state([]);
	let error: string | null = $state(null);
	let busy = $state(false);

	function load() {
		proposeSchedule(organisationId, campaignId)
			.then((loaded) => {
				proposal = loaded;
			})
			.catch((cause: unknown) => {
				error = cause instanceof Error ? cause.message : String(cause);
			});
	}

	$effect(load);

	async function take(changes: ProposedPlacement[]) {
		busy = true;
		error = null;
		try {
			await ontake(changes.map(({ release, day, at }) => ({ release_id: release.id, day, at })));
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
			// A release may have changed since it was proposed.
			load();
		} finally {
			busy = false;
		}
	}
</script>

<div class="proposal">
	<h3>Proposed schedule</h3>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if isOutdated}
		<p>
			The campaign got another first day since its schedule was made, which puts releases on a
			weekend, when their platform is quiet.
		</p>
	{/if}
	{#if proposal}
		{@const taken = proposal.changes.filter((change) => !left.includes(change.release.id))}
		{#if proposal.changes.length === 0}
			<p>Every release that can move is where it would be placed.</p>
		{:else}
			<ul>
				{#each proposal.changes as change (change.release.id)}
					{@const release = change.release}
					<li>
						<label>
							<input
								type="checkbox"
								checked={!left.includes(release.id)}
								onchange={(event) => {
									left = event.currentTarget.checked
										? left.filter((id) => id !== release.id)
										: [...left, release.id];
								}}
							/>
							<span>
								<strong>{whenPlaced(change)}</strong>
								{platformNames[release.platform]}: {release.title}
								<span class="muted">
									{release.due.kind === 'unscheduled'
										? '(had no day)'
										: `(from ${whenReleased(release)})`}
								</span>
							</span>
						</label>
					</li>
				{/each}
			</ul>
		{/if}
		{#if proposal.without_room.length > 0}
			<p>
				No room, as a platform gets three a day at most:
				{proposal.without_room
					.map((release) => `${platformNames[release.platform]}: ${release.title}`)
					.join(', ')}.
			</p>
		{/if}
		<div class="actions">
			{#if proposal.changes.length > 0}
				<button
					type="button"
					class="primary"
					disabled={busy || taken.length === 0}
					onclick={() => void take(taken)}>Use this schedule</button
				>
			{/if}
			{#if isOutdated}
				<button type="button" disabled={busy} onclick={() => void take([])}
					>Keep the schedule as it is</button
				>
			{:else}
				<button type="button" onclick={onclose}>Close</button>
			{/if}
		</div>
	{:else if error && !isOutdated}
		<button type="button" onclick={onclose}>Close</button>
	{/if}
</div>

<style>
	.proposal {
		margin: 1rem 0;
		padding: 1rem;
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		background: var(--bg);
	}

	h3 {
		margin: 0;
		font-size: 1rem;
	}

	ul {
		list-style: none;
		padding: 0;
		margin: 0.5rem 0 1rem;
	}

	label {
		display: flex;
		align-items: baseline;
		gap: 0.5rem;
		padding: 0.25rem 0;
	}

	.actions {
		display: flex;
		gap: 0.5rem;
	}

	.error {
		color: var(--danger);
	}
</style>
