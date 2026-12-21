<script lang="ts">
	import { resolve } from '$app/paths';
	import {
		ApiError,
		getDiscoveryCriteria,
		searchTwitchCategories,
		setDiscoveryCriteria
	} from '#lib/api/client.ts';
	import type { DiscoveryCriteria } from '#lib/api/generated/DiscoveryCriteria.ts';
	import type { TwitchCategory } from '#lib/api/generated/TwitchCategory.ts';
	import SuggestionList from '#lib/discovery/SuggestionList.svelte';
	import YouTubeSuggestionList from '#lib/discovery/YouTubeSuggestionList.svelte';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	let criteria: DiscoveryCriteria | null = $state(null);
	let missing = $state(false);
	let error: string | null = $state(null);
	let busy = $state(false);
	let saved = $state(false);
	/** Counts the saves; the suggestions are read again after each. */
	let criteriaVersion = $state(0);

	/** The criteria being edited. */
	let categories: TwitchCategory[] = $state([]);
	let languages = $state('');
	/** Number fields hold null while they are empty. */
	let minViewers: number | null = $state(null);
	let maxViewers: number | null = $state(null);
	let minHours: number | null = $state(null);
	let youtubeTerms = $state('');
	let minViews: number | null = $state(null);
	let maxViews: number | null = $state(null);

	let query = $state('');
	let found: TwitchCategory[] | null = $state(null);
	let searchError: string | null = $state(null);

	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	function edit(loaded: DiscoveryCriteria) {
		criteria = loaded;
		categories = [...loaded.categories];
		languages = loaded.languages.join(', ');
		minViewers = loaded.min_average_viewers;
		maxViewers = loaded.max_average_viewers;
		minHours = loaded.min_hours_per_week;
		youtubeTerms = loaded.youtube_terms.join(', ');
		minViews = loaded.min_average_views;
		maxViews = loaded.max_average_views;
	}

	$effect(() => {
		if (organisation) {
			const organisationId = organisation.id;
			const groupId = params.group;
			criteria = null;
			missing = false;
			error = null;
			getDiscoveryCriteria(organisationId, groupId).then(
				(loaded) => {
					if (organisationId === params.organisation && groupId === params.group) {
						edit(loaded);
					}
				},
				(cause: unknown) => {
					if (organisationId === params.organisation && groupId === params.group) {
						if (cause instanceof ApiError && cause.status === 404) {
							missing = true;
						} else {
							error = message(cause);
						}
					}
				}
			);
		}
	});

	async function search(event: SubmitEvent) {
		event.preventDefault();
		searchError = null;
		try {
			found = await searchTwitchCategories(params.organisation, query);
		} catch (cause) {
			found = null;
			searchError = message(cause);
		}
	}

	function add(category: TwitchCategory) {
		if (!categories.some((chosen) => chosen.id === category.id)) {
			categories = [...categories, category];
		}
		saved = false;
	}

	function remove(category: TwitchCategory) {
		categories = categories.filter((chosen) => chosen.id !== category.id);
		saved = false;
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		const organisationId = params.organisation;
		const groupId = params.group;
		busy = true;
		error = null;
		saved = false;
		try {
			const kept = await setDiscoveryCriteria(organisationId, groupId, {
				categories,
				languages: languages
					.split(',')
					.map((language) => language.trim())
					.filter((language) => language !== ''),
				min_average_viewers: minViewers,
				max_average_viewers: maxViewers,
				min_hours_per_week: minHours,
				youtube_terms: youtubeTerms
					.split(',')
					.map((term) => term.trim())
					.filter((term) => term !== ''),
				min_average_views: minViews,
				max_average_views: maxViews
			});
			if (organisationId === params.organisation && groupId === params.group) {
				edit(kept);
				saved = true;
				criteriaVersion += 1;
			}
		} catch (cause) {
			error = message(cause);
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head>
	<title>{criteria ? `${criteria.group_name} · Discovery` : 'Discovery'} · Campaigen</title>
</svelte:head>

{#if missing}
	<p>There is no such group.</p>
{:else if criteria}
	<p class="muted">
		<a
			href={resolve('/o/[organisation]/campaigns/[campaign]', {
				organisation: params.organisation,
				campaign: criteria.campaign_id
			})}>{criteria.campaign_name}</a
		>
	</p>
	<h1>{criteria.group_name}</h1>
	<p class="muted">What creators for this group look like on Twitch and YouTube.</p>

	<form class="panel" onsubmit={save}>
		<fieldset>
			<legend>Categories</legend>
			{#if categories.length === 0}
				<p class="muted">No category yet: search Twitch for the games the group's creators play.</p>
			{:else}
				<ul class="chips">
					{#each categories as category (category.id)}
						<li>
							{category.name}
							<button
								type="button"
								class="link"
								aria-label={`Remove ${category.name}`}
								onclick={() => {
									remove(category);
								}}>Remove</button
							>
						</li>
					{/each}
				</ul>
			{/if}
		</fieldset>

		<label>
			Languages
			<input
				bind:value={languages}
				placeholder="en, sv"
				oninput={() => {
					saved = false;
				}}
			/>
			<span class="muted">Twitch's two-letter codes, separated by commas; empty for any.</span>
		</label>
		<div class="numbers">
			<label>
				Fewest average viewers
				<input type="number" min="0" bind:value={minViewers} />
			</label>
			<label>
				Most average viewers
				<input type="number" min="0" bind:value={maxViewers} />
			</label>
			<label>
				Fewest hours streamed a week
				<input type="number" min="0" max="168" bind:value={minHours} />
			</label>
		</div>
		<label>
			YouTube search terms
			<input
				bind:value={youtubeTerms}
				placeholder="Aeriasong, cosy roguelike"
				oninput={() => {
					saved = false;
				}}
			/>
			<span class="muted"
				>What YouTube is searched for once a day, usually the game's name; separated by commas.</span
			>
		</label>
		<div class="numbers">
			<label>
				Fewest average views a video
				<input type="number" min="0" bind:value={minViews} />
			</label>
			<label>
				Most average views a video
				<input type="number" min="0" bind:value={maxViews} />
			</label>
		</div>
		<div class="actions">
			<button type="submit" class="primary" disabled={busy}>Save criteria</button>
			{#if saved}<span class="muted">Saved.</span>{/if}
		</div>
		{#if error}<p class="error" role="alert">{error}</p>{/if}
	</form>

	<form class="panel" onsubmit={search}>
		<label>
			Search Twitch categories
			<input bind:value={query} placeholder="Slay the Spire" />
		</label>
		<button type="submit">Search</button>
		{#if searchError}<p class="error" role="alert">{searchError}</p>{/if}
		{#if found}
			{#if found.length === 0}
				<p class="muted">No category matches.</p>
			{:else}
				<ul class="found">
					{#each found as category (category.id)}
						<li>
							{category.name}
							<button
								type="button"
								class="link"
								disabled={categories.some((chosen) => chosen.id === category.id)}
								onclick={() => {
									add(category);
								}}>Add</button
							>
						</li>
					{/each}
				</ul>
			{/if}
		{/if}
	</form>

	{#key criteriaVersion}
		<SuggestionList organisationId={params.organisation} groupId={params.group} />
		<YouTubeSuggestionList organisationId={params.organisation} groupId={params.group} />
	{/key}
{:else if error}
	<p class="error" role="alert">{error}</p>
{:else}
	<p class="muted">Loading…</p>
{/if}

<style>
	h1 {
		margin-top: 0;
	}

	.panel {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 1rem;
		margin-bottom: 1.5rem;
		display: grid;
		gap: 0.75rem;
	}

	fieldset {
		border: none;
		padding: 0;
		margin: 0;
	}

	legend {
		font-weight: 600;
		padding: 0;
		margin-bottom: 0.25rem;
	}

	.panel > button {
		justify-self: start;
	}

	label {
		display: grid;
		gap: 0.25rem;
	}

	.numbers {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr));
		gap: 0.75rem;
	}

	.chips,
	.found {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		gap: 0.25rem;
	}

	.actions {
		display: flex;
		gap: 0.75rem;
		align-items: center;
	}

	.error {
		color: var(--danger);
	}
</style>
