<script lang="ts">
	import { untrack } from 'svelte';
	import type { MailboxSummary } from '#lib/api/generated/MailboxSummary.ts';
	import type { MailDraft } from '#lib/api/generated/MailDraft.ts';
	import type { MailDraftInput } from '#lib/api/generated/MailDraftInput.ts';
	import { nonBlank } from '#lib/text.ts';

	interface Props {
		/** At least one mailbox. */
		mailboxes: MailboxSummary[];
		/** The contact's email addresses; at least one. */
		addresses: string[];
		/** The draft being rewritten, if any. */
		draft?: MailDraft;
		onsave: (input: MailDraftInput) => Promise<void>;
		oncancel: () => void;
	}

	let { mailboxes, addresses, draft, onsave, oncancel }: Props = $props();

	const initial = untrack(() => ({
		mailboxId: draft?.mailbox_id ?? mailboxes[0].id,
		to: draft?.to ?? addresses[0],
		subject: draft?.subject ?? '',
		body: draft?.body ?? ''
	}));
	let mailboxId = $state(initial.mailboxId);
	let to = $state(initial.to);
	let subject = $state(initial.subject);
	let body = $state(initial.body);
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		error = null;
		try {
			await onsave({ mailbox_id: mailboxId, to, subject, body });
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<div class="pair">
		<label>
			From
			<select bind:value={mailboxId} required>
				{#each mailboxes as mailbox (mailbox.id)}
					<option value={mailbox.id}>{mailbox.address}</option>
				{/each}
			</select>
		</label>
		<label>
			To
			<select bind:value={to} required>
				{#each addresses as address (address)}
					<option value={address}>{address}</option>
				{/each}
			</select>
		</label>
	</div>
	<label>
		Subject
		<input bind:value={subject} required maxlength="200" pattern={nonBlank} />
	</label>
	<label>
		Mail
		<textarea bind:value={body} required maxlength="20000" rows="8"></textarea>
	</label>
	<p class="muted">Saving keeps the mail as a draft. It is sent only when someone approves it.</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>Save draft</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
