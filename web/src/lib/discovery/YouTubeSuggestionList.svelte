<script lang="ts">
	import { resolve } from '$app/paths';
	import {
		addYouTubeSuggestionAsLead,
		dismissYouTubeSuggestion,
		getYouTubeSuggestions
	} from '#lib/api/client.ts';
	import type { YouTubeSuggestion } from '#lib/api/generated/YouTubeSuggestion.ts';
	import type { YouTubeSuggestions } from '#lib/api/generated/YouTubeSuggestions.ts';
	import { formatDateTime, pipelineStages } from '#lib/contacts.ts';

	interface Props {
		organisationId: string;
		groupId: string;
	}

	let { organisationId, groupId }: Props = $props();

	let suggestions: YouTubeSuggestions | null = $state(null);
	let error: string | null = $state(null);
	let busy: string | null = $state(null);
	/** Counts the requests, so only the latest one's answer is shown. */
	let latest = 0;

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	async function show(request: Promise<YouTubeSuggestions>) {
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
		void show(getYouTubeSuggestions(organisationId, groupId));
	});

	async function act(
		channel: YouTubeSuggestion,
		action: typeof dismissYouTubeSuggestion | typeof addYouTubeSuggestionAsLead
	) {
		busy = channel.channel_id;
		try {
			await show(action(organisationId, groupId, channel.channel_id));
		} finally {
			busy = null;
		}
	}

	function stageLabel(channel: YouTubeSuggestion): string {
		const stage = channel.contact?.pipeline_stage;
		return pipelineStages.find((known) => known.value === stage)?.label ?? 'Not in the pipeline';
	}

	const whole = new Intl.NumberFormat(undefined, { maximumFractionDigits: 0 });
	const oneDecimal = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });
</script>

<section class="panel">
	<h2>YouTube suggestions</h2>
	{#if suggestions}
		<p class="muted">
			{#if suggestions.scanning_since}
				Scanned once a day since {formatDateTime(suggestions.scanning_since)}, {suggestions.scans}
				{suggestions.scans === 1 ? 'scan' : 'scans'} so far.
			{:else}
				YouTube has not been scanned yet.
			{/if}
		</p>
		{#if suggestions.channels.length === 0}
			<p class="muted">No channel fits yet.</p>
		{:else}
			<table>
				<thead>
					<tr>
						<th scope="col">Channel</th>
						<th scope="col" class="number">Average views</th>
						<th scope="col" class="number">Videos a week</th>
						<th scope="col" class="number">Subscribers</th>
						<th scope="col">Last upload</th>
						<th scope="col"></th>
					</tr>
				</thead>
				<tbody>
					{#each suggestions.channels as channel (channel.channel_id)}
						<tr>
							<td>
								<a
									href={channel.handle
										? `https://www.youtube.com/${channel.handle}`
										: `https://www.youtube.com/channel/${channel.channel_id}`}
									rel="external noreferrer">{channel.title}</a
								>
							</td>
							<td class="number">{whole.format(channel.average_views)}</td>
							<td class="number">{oneDecimal.format(channel.videos_per_week)}</td>
							<td class="number"
								>{channel.subscribers === null ? 'Hidden' : whole.format(channel.subscribers)}</td
							>
							<td>{formatDateTime(channel.last_upload)}</td>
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
											onclick={() => act(channel, addYouTubeSuggestionAsLead)}>Add as lead</button
										>
										<button
											type="button"
											class="link"
											disabled={busy !== null}
											onclick={() => act(channel, dismissYouTubeSuggestion)}>Dismiss</button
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
