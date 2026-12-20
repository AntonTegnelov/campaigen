<script lang="ts">
	import { resolve } from '$app/paths';
	import {
		deleteMailDraft,
		deleteWhisperDraft,
		getInbox,
		listMailboxes,
		listTwitchAccounts,
		sendMailDraft,
		sendWhisperDraft,
		updateMailDraft,
		updateWhisperDraft
	} from '#lib/api/client.ts';
	import type { InboxItem } from '#lib/api/generated/InboxItem.ts';
	import type { MailboxSummary } from '#lib/api/generated/MailboxSummary.ts';
	import type { MailDraftInput } from '#lib/api/generated/MailDraftInput.ts';
	import type { TwitchAccountSummary } from '#lib/api/generated/TwitchAccountSummary.ts';
	import type { WhisperDraftInput } from '#lib/api/generated/WhisperDraftInput.ts';
	import DraftCard from '#lib/contacts/DraftCard.svelte';
	import MailDraftForm from '#lib/contacts/MailDraftForm.svelte';
	import WhisperDraftForm from '#lib/contacts/WhisperDraftForm.svelte';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	let items: InboxItem[] | null = $state(null);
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
			editing = null;
			error = null;
			Promise.all([
				getInbox(organisationId),
				listMailboxes(organisationId),
				listTwitchAccounts(organisationId)
			]).then(
				([loadedItems, loadedMailboxes, loadedAccounts]) => {
					if (organisationId === params.organisation) {
						items = loadedItems;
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
			const reloaded = await getInbox(organisationId);
			if (organisationId === params.organisation) {
				items = reloaded;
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
</script>

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<h1>Inbox</h1>
	<p class="muted">
		Everything waiting for a decision. Nothing here is sent until someone approves it.
	</p>

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if items}
		<section>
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
								{item.draft.from}, written by {item.draft.written_by}
							{/snippet}
						</DraftCard>
					{/if}
				</div>
			{:else}
				<p class="muted">Nothing is waiting for a decision.</p>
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
