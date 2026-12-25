<script lang="ts">
	import { resolve } from '$app/paths';
	import {
		approveAdBudgetChange,
		confirmDeliverableProposal,
		deleteAdBudgetChange,
		deleteMailDraft,
		deleteWhisperDraft,
		getAttention,
		getInbox,
		listAdBudgetChanges,
		listMailboxes,
		listTwitchAccounts,
		sendMailDraft,
		sendWhisperDraft,
		updateMailDraft,
		updateWhisperDraft
	} from '#lib/api/client.ts';
	import type { AdBudgetChange } from '#lib/api/generated/AdBudgetChange.ts';
	import type { Attention } from '#lib/api/generated/Attention.ts';
	import type { DeliverableProposal } from '#lib/api/generated/DeliverableProposal.ts';
	import type { InboxItem } from '#lib/api/generated/InboxItem.ts';
	import type { MailboxSummary } from '#lib/api/generated/MailboxSummary.ts';
	import type { MailDraftInput } from '#lib/api/generated/MailDraftInput.ts';
	import type { TwitchAccountSummary } from '#lib/api/generated/TwitchAccountSummary.ts';
	import type { WhisperDraftInput } from '#lib/api/generated/WhisperDraftInput.ts';
	import DraftCard from '#lib/contacts/DraftCard.svelte';
	import MailDraftForm from '#lib/contacts/MailDraftForm.svelte';
	import WhisperDraftForm from '#lib/contacts/WhisperDraftForm.svelte';
	import { channelLabel, describeAuthor, formatDateTime } from '#lib/contacts.ts';
	import { formatMoney, targetKey } from '#lib/money.ts';
	import AdBudgetCard from '#lib/money/AdBudgetCard.svelte';
	import { platformNames } from '#lib/releases/platforms.ts';
	import { formatDate } from '#lib/planning/timing.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	let items: InboxItem[] | null = $state(null);
	let budgetChanges: AdBudgetChange[] = $state([]);
	let attention: Attention | null = $state(null);
	let mailboxes: MailboxSummary[] = $state([]);
	let accounts: TwitchAccountSummary[] = $state([]);
	/** The draft being rewritten, if any. */
	let editing: string | null = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);

	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	$effect(() => {
		if (organisation) {
			const organisationId = organisation.id;
			items = null;
			attention = null;
			editing = null;
			error = null;
			Promise.all([
				getInbox(organisationId),
				getAttention(organisationId),
				listAdBudgetChanges(organisationId),
				listMailboxes(organisationId),
				listTwitchAccounts(organisationId)
			]).then(
				([loadedItems, loadedAttention, loadedChanges, loadedMailboxes, loadedAccounts]) => {
					if (organisationId === params.organisation) {
						items = loadedItems;
						attention = loadedAttention;
						budgetChanges = loadedChanges;
						mailboxes = loadedMailboxes;
						accounts = loadedAccounts;
					}
				},
				(cause: unknown) => {
					if (organisationId === params.organisation) {
						error = message(cause);
					}
				}
			);
		}
	});

	/** Runs a change, then shows the inbox as it is afterwards, with any error. */
	async function change(action: (organisationId: string) => Promise<unknown>) {
		const organisationId = params.organisation;
		busy = true;
		error = null;
		try {
			await action(organisationId);
		} catch (cause) {
			error = message(cause);
		}
		try {
			const [reloadedItems, reloadedAttention, reloadedChanges] = await Promise.all([
				getInbox(organisationId),
				getAttention(organisationId),
				listAdBudgetChanges(organisationId)
			]);
			if (organisationId === params.organisation) {
				items = reloadedItems;
				attention = reloadedAttention;
				budgetChanges = reloadedChanges;
			}
		} catch (cause) {
			error = message(cause);
		} finally {
			busy = false;
		}
	}

	function send(item: InboxItem) {
		const { draft } = item;
		if (!confirm(`Send to ${draft.to} from ${draft.from} now?`)) {
			return;
		}
		void change((organisationId) =>
			item.kind === 'mail'
				? sendMailDraft(organisationId, draft.id)
				: sendWhisperDraft(organisationId, draft.id)
		);
	}

	function remove(item: InboxItem) {
		if (!confirm(`Delete this draft to ${item.contact.name}?`)) {
			return;
		}
		void change((organisationId) =>
			item.kind === 'mail'
				? deleteMailDraft(organisationId, item.draft.id)
				: deleteWhisperDraft(organisationId, item.draft.id)
		);
	}

	function approveBudget(proposed: AdBudgetChange) {
		const amounts = `from ${formatMoney(proposed.from)} to ${formatMoney(proposed.to)}`;
		if (!confirm(`Change the daily budget of "${proposed.ad_campaign}" ${amounts} now?`)) {
			return;
		}
		void change((organisationId) => approveAdBudgetChange(organisationId, proposed.id));
	}

	function removeBudget(proposed: AdBudgetChange) {
		if (!confirm(`Delete this budget change of "${proposed.ad_campaign}"?`)) {
			return;
		}
		void change((organisationId) => deleteAdBudgetChange(organisationId, proposed.id));
	}

	/** Saves through the form, which shows the error if saving fails. */
	async function saveMail(id: string, input: MailDraftInput) {
		const organisationId = params.organisation;
		await updateMailDraft(organisationId, id, input);
		const reloaded = await getInbox(organisationId);
		if (organisationId === params.organisation) {
			items = reloaded;
			editing = null;
		}
	}

	async function saveWhisper(id: string, input: WhisperDraftInput) {
		const organisationId = params.organisation;
		await updateWhisperDraft(organisationId, id, input);
		const reloaded = await getInbox(organisationId);
		if (organisationId === params.organisation) {
			items = reloaded;
			editing = null;
		}
	}

	function stopEditing() {
		editing = null;
	}

	function confirmProposal(proposal: DeliverableProposal) {
		const outcome = proposal.proposed === 'verified' ? 'delivered' : 'missed';
		if (!confirm(`Mark "${proposal.description}" for ${proposal.party_name} as ${outcome}?`)) {
			return;
		}
		void change((organisationId) =>
			confirmDeliverableProposal(organisationId, proposal.deliverable_id)
		);
	}
</script>

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<h1>Inbox</h1>
	<p class="muted">
		Everything waiting for a decision. Nothing here is sent or changed until someone approves it.
	</p>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if attention}
		{@const nothing =
			attention.unanswered.length === 0 &&
			attention.deliverables_due.length === 0 &&
			attention.proposals.length === 0 &&
			attention.ads_over_plan.length === 0 &&
			attention.releases_due.length === 0 &&
			attention.outdated_schedules.length === 0 &&
			attention.not_contacted.length === 0}
		<section class="attention" aria-label="Needs attention">
			<h2>Needs attention</h2>
			{#if nothing}
				<p class="muted">Nothing needs attention.</p>
			{/if}
			<ul>
				{#each attention.proposals as proposal (proposal.deliverable_id)}
					<li>
						<a
							href={resolve('/o/[organisation]/contracts', {
								organisation: params.organisation
							})}>{proposal.description}</a
						>
						for {proposal.party_name}
						<span class="muted">
							looks {proposal.proposed === 'verified' ? 'delivered' : 'missed'}:
							{#if proposal.measure.kind === 'minutes'}
								{proposal.measure.streamed} of {proposal.measure.needed} minutes streamed in the group's
								categories
							{:else}
								uploaded
								<a href={proposal.measure.url} rel="external noreferrer">{proposal.measure.title}</a
								>, naming "{proposal.measure.term}"
							{/if}
						</span>
						<button
							type="button"
							class="link"
							disabled={busy}
							onclick={() => {
								confirmProposal(proposal);
							}}>Mark {proposal.proposed === 'verified' ? 'delivered' : 'missed'}</button
						>
					</li>
				{/each}
				{#each attention.ads_over_plan as over (targetKey(over.target) + over.planned.currency)}
					<li>
						<a href={resolve('/o/[organisation]/budget', { organisation: params.organisation })}
							>{over.name}</a
						>
						<span class="error">
							has nothing left for ads: {formatMoney(over.used)} of {formatMoney(over.planned)} planned
							is spent or owed
						</span>
						<span class="muted"
							>while {over.ad_campaigns.join(', ')} still
							{over.ad_campaigns.length === 1 ? 'runs' : 'run'}; pause
							{over.ad_campaigns.length === 1 ? 'it' : 'them'} in Google Ads</span
						>
					</li>
				{/each}
				{#each attention.deliverables_due as due (due.deliverable_id)}
					<li>
						<a
							href={resolve('/o/[organisation]/contracts', {
								organisation: params.organisation
							})}>{due.description}</a
						>
						for {due.party_name}
						<span class={due.overdue ? 'error' : 'muted'}
							>{due.overdue ? 'was due' : 'is due'} {formatDate(due.due_on)}</span
						>
					</li>
				{/each}
				{#each attention.releases_due as due (due.release_id)}
					<li>
						<a
							href={resolve('/o/[organisation]/campaigns/[campaign]', {
								organisation: params.organisation,
								campaign: due.campaign_id
							})}>{due.title}</a
						>
						{due.overdue ? 'was to be' : 'is to be'} published on {platformNames[due.platform]}
						<span class={due.overdue ? 'error' : 'muted'}
							>{due.overdue ? formatDate(due.due_on) : 'today'}{due.at === null
								? ''
								: ` at ${due.at}`}</span
						>
					</li>
				{/each}
				{#each attention.outdated_schedules as outdated (outdated.campaign_id)}
					<li>
						<a
							href={resolve('/o/[organisation]/campaigns/[campaign]', {
								organisation: params.organisation,
								campaign: outdated.campaign_id
							})}>{outdated.campaign_name}</a
						>
						<span class="muted"
							>got another first day, which puts releases on a weekend: look at its new schedule</span
						>
					</li>
				{/each}
				{#each attention.unanswered as waiting (waiting.party_id)}
					<li>
						<a
							href={resolve('/o/[organisation]/contacts/[party]', {
								organisation: params.organisation,
								party: waiting.party_id
							})}>{waiting.name}</a
						>
						<span class="muted"
							>is waiting for an answer on {channelLabel(waiting.channel)} since
							{formatDateTime(waiting.since)}</span
						>
					</li>
				{/each}
				{#each attention.not_contacted as lead (lead.party_id)}
					<li>
						<a
							href={resolve('/o/[organisation]/contacts/[party]', {
								organisation: params.organisation,
								party: lead.party_id
							})}>{lead.name}</a
						>
						<span class="muted">is a lead nobody has written to yet</span>
					</li>
				{/each}
			</ul>
		</section>
	{/if}

	{#if items}
		<h2>Waiting for approval</h2>
		<section>
			{#each budgetChanges as budgetChange (budgetChange.id)}
				<AdBudgetCard
					change={budgetChange}
					{busy}
					onapprove={() => {
						approveBudget(budgetChange);
					}}
					ondelete={() => {
						removeBudget(budgetChange);
					}}
				/>
			{/each}
			{#each items as item (item.draft.id)}
				<div class="item">
					<a
						class="contact"
						href={resolve('/o/[organisation]/contacts/[party]', {
							organisation: params.organisation,
							party: item.contact.id
						})}>{item.contact.name}</a
					>
					{#if editing === item.draft.id}
						{#if item.kind === 'mail'}
							<MailDraftForm
								{mailboxes}
								addresses={item.contact.recipients}
								draft={item.draft}
								onsave={(input: MailDraftInput) => saveMail(item.draft.id, input)}
								oncancel={stopEditing}
							/>
						{:else}
							<WhisperDraftForm
								{accounts}
								logins={item.contact.recipients}
								draft={item.draft}
								onsave={(input: WhisperDraftInput) => saveWhisper(item.draft.id, input)}
								oncancel={stopEditing}
							/>
						{/if}
					{:else}
						<DraftCard
							status={item.draft.status}
							subject={item.kind === 'mail' ? item.draft.subject : undefined}
							body={item.draft.body}
							failure={item.draft.failure}
							{busy}
							onsend={() => {
								send(item);
							}}
							onedit={() => {
								editing = item.draft.id;
							}}
							ondelete={() => {
								remove(item);
							}}
						>
							{#snippet heading()}
								{item.kind === 'mail' ? 'Mail' : 'Twitch whisper'} to {item.draft.to} from
								{item.draft.from}, written by {describeAuthor(item.draft.written_by)}
							{/snippet}
						</DraftCard>
					{/if}
				</div>
			{:else}
				{#if budgetChanges.length === 0}
					<p class="muted">Nothing is waiting for a decision.</p>
				{/if}
			{/each}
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
		padding: 0 1rem;
	}

	.attention {
		padding: 0.75rem 1rem;
		margin-bottom: 1.5rem;
	}

	.attention ul {
		margin: 0;
		padding-left: 1.25rem;
	}

	h2 {
		margin: 0 0 0.5rem;
		font-size: 1.25rem;
	}

	.item {
		padding-top: 0.75rem;
		border-bottom: 1px solid var(--border);
	}

	.item:last-child {
		border-bottom: none;
	}

	.contact {
		font-weight: 600;
	}

	.error {
		color: var(--danger);
	}
</style>
