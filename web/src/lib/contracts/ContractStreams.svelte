<script lang="ts">
	import { getContractStreams } from '#lib/api/client.ts';
	import type { ContractStreams } from '#lib/api/generated/ContractStreams.ts';
	import type { PlayedCategory } from '#lib/api/generated/PlayedCategory.ts';
	import { formatDateTime } from '#lib/contacts.ts';

	interface Props {
		organisationId: string;
		contractId: string;
	}

	let { organisationId, contractId }: Props = $props();

	let found: ContractStreams | null = $state(null);
	let error: string | null = $state(null);

	$effect(() => {
		error = null;
		getContractStreams(organisationId, contractId).then(
			(answer) => {
				found = answer;
			},
			(cause: unknown) => {
				error = cause instanceof Error ? cause.message : String(cause);
			}
		);
	});

	function played(category: PlayedCategory): string {
		const hours = Math.floor(category.minutes / 60);
		const minutes = category.minutes % 60;
		const length =
			hours > 0 ? `${String(hours)} h ${String(minutes)} min` : `${String(minutes)} min`;
		return `${category.name}, ${length}`;
	}

	const whole = new Intl.NumberFormat(undefined, { maximumFractionDigits: 0 });
</script>

<h3>Streams since signing</h3>
{#if error}
	<p class="error">{error}</p>
{:else if found}
	<p class="muted">
		While a deliverable is pending, the contact's Twitch channel is looked up every 15 minutes, so
		times played are counted in steps of 15 minutes.
	</p>
	{#if found.streams.length === 0}
		<p class="muted">No stream seen since signing.</p>
	{:else}
		<div class="scroll">
			<table>
				<thead>
					<tr>
						<th scope="col">Started</th>
						<th scope="col">Last seen live</th>
						<th scope="col">Played</th>
						<th scope="col" class="number">Average viewers</th>
						<th scope="col" class="number">Peak viewers</th>
					</tr>
				</thead>
				<tbody>
					{#each found.streams as stream (stream.stream_id)}
						<tr>
							<td>
								<a href={`https://www.twitch.tv/${stream.login}`} rel="external noreferrer"
									>{formatDateTime(stream.started_at)}</a
								>
							</td>
							<td>{formatDateTime(stream.last_seen)}</td>
							<td>
								{#each stream.categories as category (category.category_id)}
									<div>{played(category)}</div>
								{/each}
							</td>
							<td class="number">{whole.format(stream.average_viewers)}</td>
							<td class="number">{whole.format(stream.peak_viewers)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
{/if}

<style>
	h3 {
		margin: 1rem 0 0.5rem;
		font-size: 1rem;
	}

	.scroll {
		overflow-x: auto;
		margin-bottom: 1rem;
	}

	table {
		border-collapse: collapse;
		width: 100%;
	}

	th,
	td {
		padding: 0.375rem 0.5rem;
		text-align: left;
		vertical-align: top;
		border-bottom: 1px solid var(--border);
		white-space: nowrap;
	}

	.number {
		text-align: right;
	}

	.error {
		color: var(--danger);
	}
</style>
