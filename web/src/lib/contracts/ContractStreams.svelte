<script lang="ts">
	import {
		checkClip,
		clipVideoUrl,
		decideFinding,
		getContractClips,
		getContractStreams
	} from '#lib/api/client.ts';
	import type { ClipFinding } from '#lib/api/generated/ClipFinding.ts';
	import type { ContractStreams } from '#lib/api/generated/ContractStreams.ts';
	import type { Deliverable } from '#lib/api/generated/Deliverable.ts';
	import type { EvidenceClip } from '#lib/api/generated/EvidenceClip.ts';
	import type { FindingChoice } from '#lib/api/generated/FindingChoice.ts';
	import type { PlayedCategory } from '#lib/api/generated/PlayedCategory.ts';
	import { formatDateTime } from '#lib/contacts.ts';
	import ClipReview from './ClipReview.svelte';

	interface Props {
		organisationId: string;
		contractId: string;
		/** The contract's deliverables, which its clips are of. */
		deliverables: Deliverable[];
		/** The deliverable whose form is open, which holds its evidence as it was. */
		editing: string | null;
		/** Told when a deliverable's evidence grew. */
		onevidence: () => void;
	}

	let { organisationId, contractId, deliverables, editing, onevidence }: Props = $props();

	let found: ContractStreams | null = $state(null);
	let clips: EvidenceClip[] = $state([]);
	let error: string | null = $state(null);
	let busy = $state(false);
	/** Why the last thing asked of a clip did not happen, and which clip. */
	let refused: { clipId: string; reason: string } | null = $state(null);

	$effect(() => {
		error = null;
		Promise.all([
			getContractStreams(organisationId, contractId),
			getContractClips(organisationId, contractId)
		]).then(
			([streams, kept]) => {
				found = streams;
				clips = kept;
			},
			(cause: unknown) => {
				error = cause instanceof Error ? cause.message : String(cause);
			}
		);
	});

	/** Shows the clips that `action` answers, or its error at the clip it is about. */
	async function attempt(clipId: string, action: () => Promise<EvidenceClip[]>): Promise<boolean> {
		busy = true;
		refused = null;
		try {
			clips = await action();
			return true;
		} catch (cause) {
			refused = { clipId, reason: cause instanceof Error ? cause.message : String(cause) };
			return false;
		} finally {
			busy = false;
		}
	}

	async function decide(clip: EvidenceClip, finding: ClipFinding, status: FindingChoice) {
		if (status === 'confirmed' && clip.deliverable_id === editing) {
			refused = { clipId: clip.id, reason: 'Save or close the form of its deliverable first.' };
			return;
		}
		const decided = await attempt(clip.id, () =>
			decideFinding(organisationId, finding.id, { status })
		);
		if (decided && status === 'confirmed') {
			onevidence();
		}
	}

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
	const megabytes = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });

	function deliverableOf(clip: EvidenceClip): string {
		return (
			deliverables.find((deliverable) => deliverable.id === clip.deliverable_id)?.description ??
			'A deliverable'
		);
	}

	/** Which stream a clip is of, by when it started when it is listed. */
	function streamOf(clip: EvidenceClip): string {
		const stream = found?.streams.find((listed) => listed.stream_id === clip.stream_id);
		return stream ? `stream of ${formatDateTime(stream.started_at)}` : `stream ${clip.stream_id}`;
	}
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
	{#if clips.length > 0}
		<h3>Kept clips</h3>
		<p class="muted">
			A deliverable confirmed as delivered by its streams keeps a clip of each stretch that counted,
			so its evidence outlives the past broadcast. A clip can be checked against the contract's
			terms, for what minutes do not show, such as whether the store page was on the screen. What is
			found becomes evidence when you confirm it.
		</p>
		<ul class="clips">
			{#each clips as clip (clip.id)}
				<li>
					{deliverableOf(clip)}: {streamOf(clip)}, {at(clip.from_seconds)} to {at(clip.to_seconds)}
					{#if clip.state.status === 'kept'}
						<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
						<a href={clipVideoUrl(organisationId, clip.id)}>Watch</a>
						<span class="muted">({megabytes.format(clip.state.size_bytes / 1_000_000)} MB)</span>
						{#if refused?.clipId === clip.id}
							<p class="error" role="alert">{refused.reason}</p>
						{/if}
						<ClipReview
							{organisationId}
							{clip}
							{busy}
							oncheck={() => {
								void attempt(clip.id, () => checkClip(organisationId, clip.id));
							}}
							onload={() => {
								void attempt(clip.id, () => getContractClips(organisationId, contractId));
							}}
							ondecide={(finding: ClipFinding, status: FindingChoice) => {
								void decide(clip, finding, status);
							}}
						/>
					{:else if clip.state.status === 'waiting'}
						<span class="muted">waiting to be clipped</span>
						{#if clip.state.last_failure}
							<div class="muted">The last try failed: {clip.state.last_failure}</div>
						{/if}
					{:else}
						<span class="error">lost: {clip.state.reason}</span>
					{/if}
				</li>
			{/each}
		</ul>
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

	.clips {
		margin: 0 0 1rem;
		padding-left: 1.25rem;
	}
</style>
