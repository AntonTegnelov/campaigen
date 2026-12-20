<script lang="ts">
	import {
		createWhisperDraft,
		deleteWhisperDraft,
		getWhisperDrafts,
		listTwitchAccounts,
		sendWhisperDraft,
		updateWhisperDraft
	} from '#lib/api/client.ts';
	import type { Message } from '#lib/api/generated/Message.ts';
	import type { TwitchAccountSummary } from '#lib/api/generated/TwitchAccountSummary.ts';
	import type { WhisperDraft } from '#lib/api/generated/WhisperDraft.ts';
	import type { WhisperDraftInput } from '#lib/api/generated/WhisperDraftInput.ts';
	import { draftStatusLabels, sendLabels } from '#lib/contacts.ts';
	import WhisperDraftForm from '#lib/contacts/WhisperDraftForm.svelte';

	interface Props {
		organisationId: string;
		partyId: string;
		/** The contact's Twitch logins. */
		logins: string[];
		/** Called with the conversation once a whisper is sent and joins it. */
		onsent: (messages: Message[]) => void;
	}

	let { organisationId, partyId, logins, onsent }: Props = $props();

	let whispers: WhisperDraft[] = $state([]);
	let accounts: TwitchAccountSummary[] = $state([]);
	/** The whisper form that is open, if any. */
	let writing: { kind: 'new' } | { kind: 'draft'; id: string } | null = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	/** Whether the answer is still for the contact on screen. */
	function current(shownOrganisation: string, shownParty: string): boolean {
		return shownOrganisation === organisationId && shownParty === partyId;
	}

	$effect(() => {
		const shownOrganisation = organisationId;
		const shownParty = partyId;
		whispers = [];
		accounts = [];
		writing = null;
		error = null;
		Promise.all([
			getWhisperDrafts(shownOrganisation, shownParty),
			listTwitchAccounts(shownOrganisation)
		]).then(
			([loadedWhispers, loadedAccounts]) => {
				if (current(shownOrganisation, shownParty)) {
					whispers = loadedWhispers;
					accounts = loadedAccounts;
				}
			},
			(cause: unknown) => {
				if (current(shownOrganisation, shownParty)) {
					error = message(cause);
				}
			}
		);
	});

	/** Saves a whisper through the form, which shows the error if saving fails. */
	async function save(input: WhisperDraftInput) {
		const shownOrganisation = organisationId;
		const shownParty = partyId;
		const saved =
			writing?.kind === 'draft'
				? await updateWhisperDraft(shownOrganisation, writing.id, input)
				: await createWhisperDraft(shownOrganisation, shownParty, input);
		if (current(shownOrganisation, shownParty)) {
			whispers = saved;
			writing = null;
		}
	}

	/** Approves a whisper, which sends it; a failed send shows its reason on the whisper. */
	async function send(whisper: WhisperDraft) {
		if (!confirm(`Whisper ${whisper.to} from ${whisper.from} now?`)) {
			return;
		}
		const shownOrganisation = organisationId;
		const shownParty = partyId;
		busy = true;
		error = null;
		try {
			const sent = await sendWhisperDraft(shownOrganisation, whisper.id);
			if (current(shownOrganisation, shownParty)) {
				whispers = sent.whispers;
				onsent(sent.messages);
			}
		} catch (cause) {
			error = message(cause);
			const reloaded = await getWhisperDrafts(shownOrganisation, shownParty);
			if (current(shownOrganisation, shownParty)) {
				whispers = reloaded;
			}
		} finally {
			busy = false;
		}
	}

	async function remove(whisper: WhisperDraft) {
		if (!confirm(`Delete the whisper to ${whisper.to}?`)) {
			return;
		}
		const shownOrganisation = organisationId;
		const shownParty = partyId;
		busy = true;
		error = null;
		try {
			const remaining = await deleteWhisperDraft(shownOrganisation, whisper.id);
			if (current(shownOrganisation, shownParty)) {
				whispers = remaining;
			}
		} catch (cause) {
			error = message(cause);
		} finally {
			busy = false;
		}
	}
</script>

<section>
	<h2>Twitch whispers</h2>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if accounts.length === 0}
		<p class="muted">No Twitch account is connected, so whispers cannot be written yet.</p>
	{:else if logins.length === 0}
		<p class="muted">Add a Twitch login to this contact to write a whisper.</p>
	{:else if writing?.kind === 'new'}
		<WhisperDraftForm
			{accounts}
			{logins}
			onsave={save}
			oncancel={() => {
				writing = null;
			}}
		/>
	{:else}
		<button
			type="button"
			onclick={() => {
				writing = { kind: 'new' };
			}}>Write a whisper</button
		>
	{/if}
	{#each whispers as whisper (whisper.id)}
		{#if writing?.kind === 'draft' && writing.id === whisper.id}
			<WhisperDraftForm
				{accounts}
				{logins}
				draft={whisper}
				onsave={save}
				oncancel={() => {
					writing = null;
				}}
			/>
		{:else}
			<div class="whisper">
				<span class="muted">
					{draftStatusLabels[whisper.status]}: to {whisper.to} from {whisper.from}, written by
					{whisper.written_by}
				</span>
				<div class="body">{whisper.body}</div>
				{#if whisper.failure}
					<p class="error">{whisper.failure}</p>
				{/if}
				<div class="actions">
					{#if whisper.status !== 'sending'}
						<button
							type="button"
							class="primary"
							disabled={busy}
							onclick={() => {
								void send(whisper);
							}}>{sendLabels[whisper.status]}</button
						>
						<button
							type="button"
							disabled={busy}
							onclick={() => {
								writing = { kind: 'draft', id: whisper.id };
							}}>Edit</button
						>
					{/if}
					<button
						type="button"
						disabled={busy}
						onclick={() => {
							void remove(whisper);
						}}>Delete</button
					>
				</div>
			</div>
		{/if}
	{/each}
</section>

<style>
	section {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 1rem;
		margin-bottom: 1.5rem;
	}

	h2 {
		margin: 0 0 0.5rem;
		font-size: 1.25rem;
	}

	.whisper {
		padding: 0.75rem 0;
		border-bottom: 1px solid var(--border);
	}

	.whisper:last-child {
		border-bottom: none;
	}

	.body {
		white-space: pre-wrap;
	}

	.actions {
		display: flex;
		gap: 0.5rem;
	}

	.error {
		color: var(--danger);
	}
</style>
