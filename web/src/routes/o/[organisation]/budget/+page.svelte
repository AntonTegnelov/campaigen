<script lang="ts">
	import { resolve } from '$app/paths';
	import {
		createBudgetLine,
		deleteBudgetLine,
		getBudget,
		listParties,
		recordLedgerEntry,
		updateBudgetLine
	} from '#lib/api/client.ts';
	import type { BudgetLine } from '#lib/api/generated/BudgetLine.ts';
	import type { BudgetLineInput } from '#lib/api/generated/BudgetLineInput.ts';
	import type { BudgetOverview } from '#lib/api/generated/BudgetOverview.ts';
	import type { LedgerEntry } from '#lib/api/generated/LedgerEntry.ts';
	import type { LedgerEntryInput } from '#lib/api/generated/LedgerEntryInput.ts';
	import type { Money } from '#lib/api/generated/Money.ts';
	import type { Party } from '#lib/api/generated/Party.ts';
	import type { Totals } from '#lib/api/generated/Totals.ts';
	import { categoryLabel, formatMoney, targetKey, targetOptions } from '#lib/money.ts';
	import BudgetLineForm from '#lib/money/BudgetLineForm.svelte';
	import LedgerEntryForm from '#lib/money/LedgerEntryForm.svelte';
	import { formatDate } from '#lib/planning/timing.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	type Editing = { kind: 'new-line' } | { kind: 'line'; id: string } | { kind: 'new-entry' } | null;

	let overview: BudgetOverview | null = $state(null);
	/** The contacts a ledger entry can name. */
	let parties: Party[] = $state([]);
	let editing: Editing = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);
	let latestRequest = 0;

	/** The organisation in the URL, if the user is a member of it. */
	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);
	const targets = $derived(overview ? targetOptions(overview) : []);
	const targetLabels = $derived(new Map(targets.map((option) => [option.key, option.label])));

	/** Rows of the totals table: every brand, campaign and group in tree order. */
	const rows = $derived.by(() => {
		const result: { key: string; label: string; depth: number; totals: Totals }[] = [];
		for (const brand of overview?.brands ?? []) {
			result.push({ key: brand.id, label: brand.name, depth: 0, totals: brand.totals });
			for (const campaign of brand.campaigns) {
				result.push({ key: campaign.id, label: campaign.name, depth: 1, totals: campaign.totals });
				for (const group of campaign.groups) {
					result.push({ key: group.id, label: group.name, depth: 2, totals: group.totals });
				}
			}
		}
		return result;
	});

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	/** Sends a request answering with the overview; only the newest answer is shown. */
	async function request(
		action: (organisationId: string) => Promise<BudgetOverview>,
		isChange = true
	) {
		const number = ++latestRequest;
		const organisationId = params.organisation;
		const next = await action(organisationId);
		if (organisationId !== params.organisation) {
			return;
		}
		if (number === latestRequest) {
			overview = next;
		} else if (isChange) {
			// A newer request may have been answered from a snapshot taken before
			// this change committed; read again so the page shows both.
			refresh();
		}
	}

	function refresh() {
		request(getBudget, false).catch((cause: unknown) => {
			error = message(cause);
		});
	}

	$effect(() => {
		if (organisation) {
			const organisationId = organisation.id;
			overview = null;
			parties = [];
			editing = null;
			error = null;
			refresh();
			listParties(organisationId)
				.then((loaded) => {
					if (organisationId === params.organisation) {
						parties = loaded;
					}
				})
				.catch((cause: unknown) => {
					error = message(cause);
				});
		}
	});

	/** Runs a change; when it fails, shows the error beside the current state. */
	async function change(action: (organisationId: string) => Promise<BudgetOverview>) {
		busy = true;
		error = null;
		try {
			await request(action);
		} catch (cause) {
			error = message(cause);
			refresh();
		} finally {
			busy = false;
		}
	}

	/**
	 * Saves through a form, which shows the error if saving fails. Closes the
	 * form only if no other form was opened while saving.
	 */
	async function saveFromForm(action: (organisationId: string) => Promise<BudgetOverview>) {
		const savingFrom = editing;
		await request(action);
		if (editing === savingFrom) {
			editing = null;
		}
	}

	function removeLine(line: BudgetLine) {
		if (confirm(`Delete the budget line "${line.name}"?`)) {
			void change((organisationId) => deleteBudgetLine(organisationId, line.id));
		}
	}

	function correct(entry: LedgerEntry) {
		const amount = formatMoney(entry.amount);
		if (confirm(`Record a correction that cancels ${amount} to ${entry.counterparty}?`)) {
			void change((organisationId) =>
				recordLedgerEntry(organisationId, {
					target: entry.target,
					occurred_on: entry.occurred_on,
					amount: { amount_minor: -entry.amount.amount_minor, currency: entry.amount.currency },
					counterparty: entry.counterparty,
					party_id: entry.party_id,
					category: entry.category,
					description: `Correction of the entry from ${formatDate(entry.occurred_on)}`,
					corrects_entry_id: entry.id
				})
			);
		}
	}

	function stopEditing() {
		editing = null;
	}
</script>

{#snippet amounts(list: Money[])}
	{#each list as money (money.currency)}
		<div>{formatMoney(money)}</div>
	{:else}
		<div class="muted">-</div>
	{/each}
{/snippet}

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<h1>Budget</h1>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if overview}
		<section>
			<h2>Planned, committed and spent</h2>
			<p class="muted">Committed money is the fees of signed contracts.</p>
			{#if rows.length === 0}
				<p class="muted">
					Add a brand on the plan first; money is planned for brands, campaigns and groups.
				</p>
			{:else}
				<table>
					<thead>
						<tr><th></th><th>Planned</th><th>Committed</th><th>Spent</th></tr>
					</thead>
					<tbody>
						{#each rows as row (row.key)}
							<tr class={`depth-${String(row.depth)}`}>
								<th scope="row">{row.label}</th>
								<td>{@render amounts(row.totals.planned)}</td>
								<td>{@render amounts(row.totals.committed)}</td>
								<td>{@render amounts(row.totals.spent)}</td>
							</tr>
						{/each}
					</tbody>
					<tfoot>
						<tr>
							<th scope="row">{organisation.name}</th>
							<td>{@render amounts(overview.totals.planned)}</td>
							<td>{@render amounts(overview.totals.committed)}</td>
							<td>{@render amounts(overview.totals.spent)}</td>
						</tr>
					</tfoot>
				</table>
			{/if}
		</section>

		<section>
			<h2>Budget lines</h2>
			<p class="muted">
				Money planned for a brand's always-on work, a campaign or a group. Each level's total
				includes the levels under it.
			</p>
			{#if overview.lines.length > 0}
				<ul>
					{#each overview.lines as line (line.id)}
						<li>
							{#if editing?.kind === 'line' && editing.id === line.id}
								<BudgetLineForm
									{targets}
									{line}
									onsave={(input: BudgetLineInput) =>
										saveFromForm((organisationId) =>
											updateBudgetLine(organisationId, line.id, input)
										)}
									oncancel={stopEditing}
								/>
							{:else}
								<div class="row">
									<div>
										<strong>{line.name}</strong>
										<span class="amount">{formatMoney(line.amount)}</span>
										<div class="muted">{targetLabels.get(targetKey(line.target))}</div>
									</div>
									<div class="row-actions">
										<button
											type="button"
											class="link"
											onclick={() => {
												editing = { kind: 'line', id: line.id };
											}}>Edit</button
										>
										<button
											type="button"
											class="link"
											disabled={busy}
											onclick={() => {
												removeLine(line);
											}}>Delete</button
										>
									</div>
								</div>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
			{#if editing?.kind === 'new-line'}
				<BudgetLineForm
					{targets}
					onsave={(input: BudgetLineInput) =>
						saveFromForm((organisationId) => createBudgetLine(organisationId, input))}
					oncancel={stopEditing}
				/>
			{:else if targets.length > 0}
				<button
					type="button"
					onclick={() => {
						editing = { kind: 'new-line' };
					}}>Add budget line</button
				>
			{/if}
		</section>

		<section>
			<h2>Ledger</h2>
			<p class="muted">
				Money actually spent or returned. Entries are never changed; a mistake is fixed by a
				correction.
			</p>
			{#if overview.entries.length > 0}
				<ul>
					{#each overview.entries as entry (entry.id)}
						<li>
							<div class="row">
								<div>
									{#if entry.party_id !== null}
										<strong
											><a
												href={resolve('/o/[organisation]/contacts/[party]', {
													organisation: params.organisation,
													party: entry.party_id
												})}>{entry.counterparty}</a
											></strong
										>
									{:else}
										<strong>{entry.counterparty}</strong>
									{/if}
									<span class="amount">{formatMoney(entry.amount)}</span>
									<div class="muted">
										{formatDate(entry.occurred_on)}, {categoryLabel(entry.category)}, {targetLabels.get(
											targetKey(entry.target)
										)}
									</div>
									{#if entry.description}
										<div>{entry.description}</div>
									{/if}
									<div class="muted small">Recorded by {entry.recorded_by}</div>
								</div>
								<div class="row-actions">
									{#if entry.corrects_entry_id !== null}
										<span class="muted">Correction</span>
									{:else if entry.corrected_by_entry_id !== null}
										<span class="muted">Corrected</span>
									{:else}
										<button
											type="button"
											class="link"
											disabled={busy}
											onclick={() => {
												correct(entry);
											}}>Correct</button
										>
									{/if}
								</div>
							</div>
						</li>
					{/each}
				</ul>
			{/if}
			{#if editing?.kind === 'new-entry'}
				<LedgerEntryForm
					{targets}
					{parties}
					onsave={(input: LedgerEntryInput) =>
						saveFromForm((organisationId) => recordLedgerEntry(organisationId, input))}
					oncancel={stopEditing}
				/>
			{:else if targets.length > 0}
				<button
					type="button"
					onclick={() => {
						editing = { kind: 'new-entry' };
					}}>Record spend</button
				>
			{/if}
		</section>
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
		overflow-x: auto;
	}

	h2 {
		margin: 0;
		font-size: 1.25rem;
	}

	section > .muted {
		margin-top: 0.25rem;
	}

	table {
		width: 100%;
		border-collapse: collapse;
		margin-top: 0.75rem;
	}

	th,
	td {
		vertical-align: top;
		text-align: left;
		padding: 0.375rem 0.5rem;
		border-bottom: 1px solid var(--border);
		font-weight: normal;
	}

	td {
		text-align: right;
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}

	thead th {
		text-align: right;
		color: var(--muted);
		font-size: 0.875rem;
	}

	tr.depth-0 th {
		font-weight: 600;
	}

	tr.depth-1 th {
		padding-left: 1.5rem;
	}

	tr.depth-2 th {
		padding-left: 3rem;
		color: var(--muted);
	}

	tfoot th,
	tfoot td {
		font-weight: 600;
		border-bottom: none;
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
		gap: 0.75rem;
	}

	.amount {
		margin-left: 0.5rem;
		font-variant-numeric: tabular-nums;
	}

	.small {
		font-size: 0.875rem;
	}

	.error {
		color: var(--danger);
	}
</style>
