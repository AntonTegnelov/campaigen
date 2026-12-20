<script lang="ts">
	import { untrack } from 'svelte';
	import type { TwitchAccountSummary } from '#lib/api/generated/TwitchAccountSummary.ts';
	import type { WhisperDraft } from '#lib/api/generated/WhisperDraft.ts';
	import type { WhisperDraftInput } from '#lib/api/generated/WhisperDraftInput.ts';

	interface Props {
		/** At least one account. */
		accounts: TwitchAccountSummary[];
		/** The contact's Twitch logins; at least one. */
		logins: string[];
		/** The whisper being rewritten, if any. */
		draft?: WhisperDraft;
		onsave: (input: WhisperDraftInput) => Promise<void>;
		oncancel: () => void;
	}

	let { accounts, logins, draft, onsave, oncancel }: Props = $props();

	const initial = untrack(() => ({
		accountId: draft?.account_id ?? accounts[0].id,
		// The server keeps the recipient lower-cased; the contact's login may not be.
		to: logins.find((login) => login.toLowerCase() === draft?.to) ?? logins[0],
		body: draft?.body ?? ''
	}));
	let accountId = $state(initial.accountId);
	let to = $state(initial.to);
	let body = $state(initial.body);
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		error = null;
		try {
			await onsave({ account_id: accountId, to, body });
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
			<select bind:value={accountId} required>
				{#each accounts as account (account.id)}
					<option value={account.id}>{account.login}</option>
				{/each}
			</select>
		</label>
		<label>
			To
			<select bind:value={to} required>
				{#each logins as login (login)}
					<option value={login}>{login}</option>
				{/each}
			</select>
		</label>
	</div>
	<label>
		Whisper
		<textarea bind:value={body} required maxlength="500" rows="4"></textarea>
	</label>
	<p class="muted">
		Saving keeps the whisper as a draft. It is sent only when someone approves it. Twitch may drop a
		whisper to someone who does not accept whispers from strangers without saying so.
	</p>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>Save draft</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
