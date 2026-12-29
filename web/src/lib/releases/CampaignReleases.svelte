<script lang="ts">
	import {
		createRelease,
		deleteRelease,
		getReleases,
		pinRelease,
		publishRelease,
		shortUrl,
		takeSchedule,
		updateRelease
	} from '#lib/api/client.ts';
	import type { Placement } from '#lib/api/generated/Placement.ts';
	import type { Release } from '#lib/api/generated/Release.ts';
	import type { ReleaseBoard } from '#lib/api/generated/ReleaseBoard.ts';
	import type { ReleaseInput } from '#lib/api/generated/ReleaseInput.ts';
	import { platformNames } from './platforms.ts';
	import ReleaseForm from './ReleaseForm.svelte';
	import ScheduleProposal from './ScheduleProposal.svelte';
	import { whenReleased } from './when.ts';

	interface Props {
		organisationId: string;
		campaignId: string;
	}

	let { organisationId, campaignId }: Props = $props();

	let board: ReleaseBoard | null = $state(null);
	/** The release whose form is open; `new` for one that is added. */
	let editing: string | null = $state(null);
	/** The release whose link is being noted. */
	let publishing: string | null = $state(null);
	let link = $state('');
	let proposing = $state(false);
	let busy = $state(false);
	let error: string | null = $state(null);
	let latestRequest = 0;

	/** Only the newest answer is shown. */
	async function request(action: () => Promise<ReleaseBoard>) {
		const number = ++latestRequest;
		const next = await action();
		if (number === latestRequest) {
			board = next;
			// It was made from the releases as they were.
			proposing = false;
		}
	}

	$effect(() => {
		const [organisation, campaign] = [organisationId, campaignId];
		board = null;
		editing = null;
		publishing = null;
		proposing = false;
		error = null;
		request(() => getReleases(organisation, campaign)).catch((cause: unknown) => {
			error = cause instanceof Error ? cause.message : String(cause);
		});
	});

	async function change(action: () => Promise<ReleaseBoard>): Promise<boolean> {
		busy = true;
		error = null;
		try {
			await request(action);
			return true;
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
			return false;
		} finally {
			busy = false;
		}
	}

	/** Saves through a form, which shows the error if saving fails. */
	async function saveFromForm(action: () => Promise<ReleaseBoard>) {
		await request(action);
		editing = null;
	}

	function remove(release: Release) {
		if (confirm(`Take "${release.title}" on ${platformNames[release.platform]} out?`)) {
			void change(() => deleteRelease(organisationId, release.id));
		}
	}

	async function publish(event: SubmitEvent, release: Release) {
		event.preventDefault();
		if (await change(() => publishRelease(organisationId, release.id, link))) {
			publishing = null;
		}
	}
</script>

<section>
	<h2>Releases</h2>
	<p class="muted">
		Which finished video is published where and when. You publish it yourself and note the link.
		Those without a day get one when you have a schedule proposed.
	</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if board}
		{#if board.releases.length > 0}
			<ul>
				{#each board.releases as release (release.id)}
					<li>
						{#if editing === release.id}
							<ReleaseForm
								videos={board.videos}
								{release}
								onsave={(input: ReleaseInput) =>
									saveFromForm(() => updateRelease(organisationId, release.id, input))}
								oncancel={() => {
									editing = null;
								}}
							/>
						{:else}
							<div class="row">
								<div>
									<strong>{release.title}</strong>
									<div class="muted">
										{platformNames[release.platform]}, {whenReleased(release)}{release.pinned
											? ', pinned'
											: ''}{release.strong ? ', one of the strongest' : ''}
									</div>
									{#if release.text}
										<div class="text">{release.text}</div>
									{/if}
									{#if release.link}
										<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a page of the platform, not of this app -->
										<a href={release.link} target="_blank" rel="noreferrer">Published</a>
									{:else if release.video}
										<!-- eslint-disable svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
										<a
											href={shortUrl(organisationId, release.video.id)}
											download="{release.title}.mp4">Download the video</a
										>
										<!-- eslint-enable svelte/no-navigation-without-resolve -->
									{:else}
										<span class="error">Its video was deleted.</span>
									{/if}
								</div>
								<div class="row-actions">
									{#if release.link}
										<button
											type="button"
											class="link"
											disabled={busy}
											onclick={() => {
												void change(() => publishRelease(organisationId, release.id, null));
											}}>Take the link back</button
										>
									{:else}
										<button
											type="button"
											class="link"
											onclick={() => {
												publishing = release.id;
												link = '';
											}}>Mark as published</button
										>
										<button
											type="button"
											class="link"
											disabled={busy}
											onclick={() => {
												void change(async () => {
													await pinRelease(organisationId, release.id, !release.pinned);
													return getReleases(organisationId, campaignId);
												});
											}}>{release.pinned ? 'Unpin' : 'Pin'}</button
										>
										<button
											type="button"
											class="link"
											onclick={() => {
												editing = release.id;
											}}>Edit</button
										>
									{/if}
									<button
										type="button"
										class="link"
										disabled={busy}
										onclick={() => {
											remove(release);
										}}>Take out</button
									>
								</div>
							</div>
							{#if publishing === release.id && release.link === null}
								<form class="panel-form" onsubmit={(event) => void publish(event, release)}>
									<label>
										Link to it on {platformNames[release.platform]}
										<input type="url" bind:value={link} required placeholder="https://" />
									</label>
									<div class="actions">
										<button type="submit" class="primary" disabled={busy}>Save</button>
										<button
											type="button"
											onclick={() => {
												publishing = null;
											}}>Cancel</button
										>
									</div>
								</form>
							{/if}
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if proposing || board.is_outdated}
			<!-- Another one for other releases. -->
			{#key board}
				<ScheduleProposal
					{organisationId}
					{campaignId}
					isOutdated={board.is_outdated}
					ontake={(placements: Placement[]) =>
						request(() => takeSchedule(organisationId, campaignId, placements))}
					onclose={() => {
						proposing = false;
					}}
				/>
			{/key}
		{/if}
		{#if editing === 'new'}
			<ReleaseForm
				videos={board.videos}
				onsave={(input: ReleaseInput) =>
					saveFromForm(() => createRelease(organisationId, campaignId, input))}
				oncancel={() => {
					editing = null;
				}}
			/>
		{:else if board.videos.length > 0}
			<button
				type="button"
				onclick={() => {
					editing = 'new';
				}}>Add release</button
			>
			{#if !proposing && !board.is_outdated && board.releases.some((release) => release.link === null)}
				<button
					type="button"
					onclick={() => {
						proposing = true;
					}}>Propose a schedule</button
				>
			{/if}
		{:else}
			<p class="muted">Accept a finished video of the brand first.</p>
		{/if}
	{/if}
</section>

<style>
	section {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 1rem;
		margin-top: 1.5rem;
	}

	h2 {
		margin: 0;
		font-size: 1.25rem;
	}

	section > .muted {
		margin-top: 0.25rem;
	}

	ul {
		list-style: none;
		padding: 0;
		margin: 0 0 1rem;
	}

	li {
		padding: 0.5rem 0;
		border-bottom: 1px solid var(--border);
	}

	li:last-child {
		border-bottom: none;
	}

	.row {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: flex-start;
		gap: 0.25rem 1rem;
	}

	.row > :first-child {
		flex: 1 1 14rem;
	}

	.row-actions {
		display: flex;
		flex-wrap: wrap;
		justify-content: flex-end;
		gap: 0.75rem;
	}

	.text {
		white-space: pre-line;
	}

	.error {
		color: var(--danger);
	}
</style>
