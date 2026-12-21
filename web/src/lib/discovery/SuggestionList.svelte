<script lang="ts">
	import { resolve } from '$app/paths';
	import { addSuggestionAsLead, dismissSuggestion, getSuggestions } from '#lib/api/client.ts';
	import type { Suggestion } from '#lib/api/generated/Suggestion.ts';
	import type { Suggestions } from '#lib/api/generated/Suggestions.ts';
	import { formatDateTime, pipelineStages } from '#lib/contacts.ts';

	interface Props {
		organisationId: string;
		groupId: string;
	}

	let { organisationId, groupId }: Props = $props();

	let suggestions: Suggestions | null = $state(null);
	let error: string | null = $state(null);
	let busy: string | null = $state(null);
	/** Counts the requests, so only the latest one's answer is shown. */
	let latest = 0;

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	async function show(request: Promise<Suggestions>) {
		latest += 1;
		const mine = latest;
		error = null;
		try {
			const answer = await request;
			if (mine === latest) {
				suggestions = answer;
			}
		} catch (cause) {
			if (mine === latest) {
				error = message(cause);
			}
		}
	}

	$effect(() => {
		void show(getSuggestions(organisationId, groupId));
	});

	async function act(
		channel: Suggestion,
		action: typeof dismissSuggestion | typeof addSuggestionAsLead
	) {
		busy = channel.channel_id;
		try {
			await show(action(organisationId, groupId, channel.channel_id));
		} finally {
			busy = null;
		}
	}

	function stageLabel(channel: Suggestion): string {
		const stage = channel.contact?.pipeline_stage;
		return pipelineStages.find((known) => known.value === stage)?.label ?? 'Not in the pipeline';
	}

	const whole = new Intl.NumberFormat(undefined, { maximumFractionDigits: 0 });
</script>

<section class="panel">
	<h2>Twitch suggestions</h2>
	{#if suggestions}
		<p class="muted">
			{#if suggestions.sampling_since}
				Sampled every quarter of an hour since {formatDateTime(suggestions.sampling_since)}, {suggestions.rounds}
				{suggestions.rounds === 1 ? 'round' : 'rounds'} so far.
			{:else}
				Sampling has not run yet.
			{/if}
		</p>
		{#if suggestions.channels.length === 0}
			<p class="muted">No channel fits yet.</p>
		{:else}
			<table>
				<thead>
					<tr>
						<th scope="col">Channel</th>
						<th scope="col" class="number">Average viewers</th>
						<th scope="col" class="number">Peak</th>
						<th scope="col" class="number">Hours a week</th>
						<th scope="col" class="number">In these categories</th>
						<th scope="col">Last seen</th>
						<th scope="col"></th>
					</tr>
				</thead>
				<tbody>
					{#each suggestions.channels as channel (channel.channel_id)}
						<tr>
							<td>
								<a href={`https://www.twitch.tv/${channel.login}`} rel="external noreferrer"
									>{channel.display_name}</a
								>
							</td>
							<td class="number">{whole.format(channel.average_viewers)}</td>
							<td class="number">{whole.format(channel.peak_viewers)}</td>
							<td class="number">{whole.format(channel.hours_per_week)}</td>
							<td class="number">{whole.format(channel.category_share * 100)}%</td>
							<td>{formatDateTime(channel.last_seen)}</td>
							<td
								><div class="actions">
									{#if channel.contact}
										<a
											href={resolve('/o/[organisation]/contacts/[party]', {
												organisation: organisationId,
												party: channel.contact.party_id
											})}>Contact, {stageLabel(channel)}</a
										>
									{:else}
										<button
											type="button"
											disabled={busy !== null}
											onclick={() => act(channel, addSuggestionAsLead)}>Add as lead</button
										>
										<button
											type="button"
											class="link"
											disabled={busy !== null}
											onclick={() => act(channel, dismissSuggestion)}>Dismiss</button
										>
									{/if}
								</div></td
							>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
	{:else if !error}
		<p class="muted">Loading…</p>
	{/if}
	{#if error}<p class="error" role="alert">{error}</p>{/if}
</section>

<style>
	.panel {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 1rem;
		margin-bottom: 1.5rem;
		overflow-x: auto;
	}

	h2 {
		margin-top: 0;
	}

	table {
		border-collapse: collapse;
		width: 100%;
	}

	th,
	td {
		padding: 0.375rem 0.5rem;
		text-align: left;
		border-bottom: 1px solid var(--border);
		white-space: nowrap;
	}

	.number {
		text-align: right;
	}

	.actions {
		display: flex;
		gap: 0.5rem;
		justify-content: flex-end;
	}

	.error {
		color: var(--danger);
	}
</style>
