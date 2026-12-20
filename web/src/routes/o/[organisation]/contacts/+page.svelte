<script lang="ts">
	import { BoardRequests } from '#lib/board.ts';
	import { resolve } from '$app/paths';
	import {
		createParty,
		listMailboxes,
		listParties,
		listTwitchAccounts,
		searchContacts,
		setPartyStage
	} from '#lib/api/client.ts';
	import type { Party } from '#lib/api/generated/Party.ts';
	import type { PartyInput } from '#lib/api/generated/PartyInput.ts';
	import type { PipelineStage } from '#lib/api/generated/PipelineStage.ts';
	import ConnectedAccounts from '#lib/contacts/ConnectedAccounts.svelte';
	import PartyForm from '#lib/contacts/PartyForm.svelte';
	import type { SearchHit } from '#lib/api/generated/SearchHit.ts';
	import {
		channelLabel,
		describeIdentity,
		formatDateTime,
		kindLabel,
		pipelineStages
	} from '#lib/contacts.ts';
	import { nonBlank } from '#lib/text.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	let parties = $state<Party[] | null>(null);
	let adding = $state(false);
	let busy = $state(false);
	let error: string | null = $state(null);
	let searchText = $state('');
	/** The hits of the last search, or `null` when no search is shown. */
	let hits: SearchHit[] | null = $state(null);
	let searchError: string | null = $state(null);
	/** Counts searches, so only the newest one's answer is shown. */
	let latestSearch = 0;
	/** The id of the card being dragged to another stage. */
	let draggedId: string | null = $state(null);

	/** The organisation in the URL, if the user is a member of it. */
	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);

	const requests = new BoardRequests<Party[]>({
		read: listParties,
		organisation: () => params.organisation,
		show: (next) => {
			parties = next;
		},
		showError: (next) => {
			error = next;
		},
		setBusy: (next) => {
			busy = next;
		}
	});

	const offPipeline = $derived(parties?.filter((party) => party.pipeline_stage === null) ?? []);

	$effect(() => {
		if (organisation) {
			parties = null;
			adding = false;
			clearSearch();
			error = null;
			requests.refresh();
		}
	});

	function partiesIn(stage: PipelineStage): Party[] {
		return parties?.filter((party) => party.pipeline_stage === stage) ?? [];
	}

	/** Moves a party; when that fails, shows the error beside the current state. */
	async function move(party: Party, stage: PipelineStage | null) {
		if (party.pipeline_stage === stage) {
			return;
		}
		await requests.change((organisationId) =>
			setPartyStage(organisationId, party.id, { pipeline_stage: stage })
		);
	}

	function dropInto(stage: PipelineStage) {
		const party = parties?.find((candidate) => candidate.id === draggedId);
		draggedId = null;
		if (party && !busy) {
			void move(party, stage);
		}
	}

	async function search() {
		const number = ++latestSearch;
		searchError = null;
		try {
			const found = await searchContacts(params.organisation, { text: searchText });
			if (number === latestSearch) {
				hits = found;
			}
		} catch (cause) {
			if (number === latestSearch) {
				searchError = cause instanceof Error ? cause.message : String(cause);
			}
		}
	}

	function clearSearch() {
		latestSearch++;
		hits = null;
		searchError = null;
		searchText = '';
	}

	function describeHit(hit: SearchHit): string {
		const found = hit.found_in;
		return found.kind === 'contact'
			? 'Contact details'
			: `${channelLabel(found.channel)} message, ${formatDateTime(found.sent_at)}`;
	}

	/** Saves through the form, which shows the error if saving fails. */
	async function add(input: PartyInput) {
		const organisationId = params.organisation;
		await createParty(organisationId, input);
		adding = false;
		if (organisationId === params.organisation) {
			requests.refresh();
		}
	}
</script>

{#snippet card(party: Party)}
	<li
		draggable="true"
		class:dragged={draggedId === party.id}
		ondragstart={(event) => {
			draggedId = party.id;
			// Some browsers only start a drag that carries data.
			event.dataTransfer?.setData('text/plain', party.id);
			if (event.dataTransfer) {
				event.dataTransfer.effectAllowed = 'move';
			}
		}}
		ondragend={() => {
			draggedId = null;
		}}
	>
		<a
			href={resolve('/o/[organisation]/contacts/[party]', {
				organisation: params.organisation,
				party: party.id
			})}>{party.name}</a
		>
		<div class="muted">
			{[kindLabel(party.kind), ...party.identities.map(describeIdentity)].join(', ')}
		</div>
		<select
			aria-label={`Pipeline stage of ${party.name}`}
			value={party.pipeline_stage ?? ''}
			disabled={busy}
			onchange={(event) => {
				const select = event.currentTarget;
				const chosen = select.value === '' ? null : (select.value as PipelineStage);
				void move(party, chosen).then(() => {
					// The browser shows the choice already; a failed move leaves the
					// party where it was, which the unchanged prop would not re-apply.
					if (error !== null) {
						select.value = party.pipeline_stage ?? '';
					}
				});
			}}
		>
			<option value="">Not in the pipeline</option>
			{#each pipelineStages as option (option.value)}
				<option value={option.value}>{option.label}</option>
			{/each}
		</select>
	</li>
{/snippet}

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<h1>Contacts</h1>

	<ConnectedAccounts
		organisationId={organisation.id}
		service="Gmail"
		connectPath="/mail/connect"
		outcomeParameter="mailbox"
		grantHint="Grant both reading and sending mail"
		load={async (organisationId: string) =>
			(await listMailboxes(organisationId)).map((mailbox) => ({
				id: mailbox.id,
				name: mailbox.address,
				needs_reconnect: mailbox.needs_reconnect
			}))}
	/>
	<ConnectedAccounts
		organisationId={organisation.id}
		service="Twitch"
		connectPath="/twitch/connect"
		outcomeParameter="twitch"
		grantHint="Grant sending whispers"
		load={async (organisationId: string) =>
			(await listTwitchAccounts(organisationId)).map((account) => ({
				id: account.id,
				name: account.login,
				needs_reconnect: account.needs_reconnect
			}))}
	/>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if parties}
		{#if adding}
			<PartyForm
				onsave={add}
				oncancel={() => {
					adding = false;
				}}
			/>
		{:else}
			<button
				type="button"
				onclick={() => {
					adding = true;
				}}>Add contact</button
			>
		{/if}

		<section>
			<h2>Search</h2>
			<form
				class="search"
				role="search"
				onsubmit={(event) => {
					event.preventDefault();
					void search();
				}}
			>
				<input
					type="search"
					aria-label="Search contacts and conversations"
					placeholder="Names, addresses, notes, messages"
					required
					pattern={nonBlank}
					bind:value={searchText}
				/>
				<button type="submit">Search</button>
				{#if hits !== null}
					<button type="button" onclick={clearSearch}>Clear</button>
				{/if}
			</form>
			{#if searchError}
				<p class="error" role="alert">{searchError}</p>
			{/if}
			{#if hits !== null}
				{#if hits.length === 0}
					<p class="muted">Nothing matches.</p>
				{:else}
					<ol class="hits">
						{#each hits as hit, index (index)}
							<li>
								<a
									href={resolve('/o/[organisation]/contacts/[party]', {
										organisation: params.organisation,
										party: hit.party_id
									})}>{hit.party_name}</a
								>
								<span class="muted">{describeHit(hit)}</span>
								<p>{hit.snippet}</p>
							</li>
						{/each}
					</ol>
				{/if}
			{/if}
		</section>

		<section>
			<h2>Pipeline</h2>
			<p class="muted">Drag a contact to another stage, or choose the stage on its card.</p>
			<div class="board">
				{#each pipelineStages as stage (stage.value)}
					{@const inStage = partiesIn(stage.value)}
					<div
						class="column"
						role="group"
						aria-label={stage.label}
						ondragover={(event) => {
							event.preventDefault();
						}}
						ondrop={(event) => {
							event.preventDefault();
							dropInto(stage.value);
						}}
					>
						<h3>{stage.label} <span class="muted">{inStage.length}</span></h3>
						<ul>
							{#each inStage as party (party.id)}
								{@render card(party)}
							{/each}
						</ul>
					</div>
				{/each}
			</div>
		</section>

		{#if offPipeline.length > 0}
			<section>
				<h2>Not in the pipeline</h2>
				<ul class="plain">
					{#each offPipeline as party (party.id)}
						{@render card(party)}
					{/each}
				</ul>
			</section>
		{/if}
	{/if}
{/if}

<style>
	h1 {
		margin-top: 0;
	}

	section {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 1rem;
		margin-top: 1.5rem;
	}

	h2 {
		margin: 0 0 0.5rem;
		font-size: 1.25rem;
	}

	h3 {
		margin: 0 0 0.5rem;
		font-size: 1rem;
	}

	.board {
		display: grid;
		grid-auto-flow: column;
		grid-auto-columns: minmax(8.5rem, 1fr);
		gap: 0.75rem;
		overflow-x: auto;
	}

	.column {
		background: var(--bg);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 0.75rem;
		min-height: 6rem;
	}

	ul {
		list-style: none;
		padding: 0;
		margin: 0;
		display: grid;
		gap: 0.5rem;
	}

	ul.plain {
		grid-template-columns: repeat(auto-fill, minmax(11rem, 1fr));
	}

	li {
		display: grid;
		gap: 0.375rem;
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.375rem;
		padding: 0.5rem;
		cursor: grab;
		overflow-wrap: anywhere;
	}

	.search {
		display: flex;
		gap: 0.5rem;
		flex-wrap: wrap;
	}

	.search input {
		flex: 1 1 14rem;
	}

	ol.hits {
		list-style: none;
		padding: 0;
		margin: 0.75rem 0 0;
		display: grid;
		gap: 0.5rem;
	}

	ol.hits li {
		cursor: auto;
		display: block;
	}

	ol.hits a {
		color: var(--text);
		font-weight: 600;
		margin-right: 0.5rem;
	}

	ol.hits p {
		margin: 0.25rem 0 0;
		white-space: pre-line;
	}

	li.dragged {
		opacity: 0.5;
	}

	li a {
		color: var(--text);
		font-weight: 600;
	}

	li select {
		width: 100%;
	}

	.error {
		color: var(--danger);
	}
</style>
