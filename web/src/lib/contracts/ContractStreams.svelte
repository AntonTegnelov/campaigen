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

	/** A time into a broadcast, such as "0:45:00". */
	function at(seconds: number): string {
		const hours = Math.floor(seconds / 3600);
		const minutes = String(Math.floor(seconds / 60) % 60).padStart(2, '0');
		return `${String(hours)}:${minutes}:${String(seconds % 60).padStart(2, '0')}`;
	}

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
		times played are counted in steps of 15 minutes. Once a stream ends, its past broadcast is
		linked when the channel keeps one; Twitch keeps them for 7 days at least, longer for some
		channels.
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
						<th scope="col">Past broadcast</th>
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
									<div>
										{played(category)}
										{#each category.vod_links as link (link.url)}
											<a href={link.url} rel="external noreferrer">from {at(link.from_seconds)}</a>
										{/each}
									</div>
								{/each}
							</td>
							<td class="number">{whole.format(stream.average_viewers)}</td>
							<td class="number">{whole.format(stream.peak_viewers)}</td>
							<td>
								{#if stream.vod}
									<a href={stream.vod.url} rel="external noreferrer">Watch</a>
									<div class="muted">
										kept at least until {formatDateTime(stream.vod.kept_until)}
									</div>
								{:else}
									<span class="muted">None yet</span>
								{/if}
							</td>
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
