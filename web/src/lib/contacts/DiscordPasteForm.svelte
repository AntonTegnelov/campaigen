<script lang="ts">
	import type { DiscordPaste } from '#lib/api/generated/DiscordPaste.ts';
	import type { PastePreview } from '#lib/api/generated/PastePreview.ts';
	import { formatDateTime } from '#lib/contacts.ts';

	interface Props {
		/** The contact's name. */
		name: string;
		onpreview: (paste: DiscordPaste) => Promise<PastePreview>;
		onfile: (paste: DiscordPaste) => Promise<void>;
		oncancel: () => void;
	}

	let { name, onpreview, onfile, oncancel }: Props = $props();

	let text = $state('');
	let preview: PastePreview | null = $state(null);
	let contactAuthor: string | null = $state(null);
	let error: string | null = $state(null);
	let working = $state(false);

	/** The paste with the browser's own UTC offset, which Discord's times are in. */
	function paste(): DiscordPaste {
		return {
			text,
			utc_offset_minutes: -new Date().getTimezoneOffset(),
			contact_author: contactAuthor
		};
	}

	async function run(action: () => Promise<void>) {
		working = true;
		error = null;
		try {
			await action();
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			working = false;
		}
	}

	function onread(event: SubmitEvent) {
		event.preventDefault();
		void run(async () => {
			preview = await onpreview(paste());
			contactAuthor = preview.contact_author;
		});
	}

	function onsubmitFile(event: SubmitEvent) {
		event.preventDefault();
		void run(() => onfile(paste()));
	}
</script>

{#if preview}
	<form class="panel-form" onsubmit={onsubmitFile}>
		<fieldset>
			<legend>Who is {name} in this conversation?</legend>
			{#each preview.authors as author (author)}
				<label class="choice">
					<input type="radio" bind:group={contactAuthor} value={author} required />
					{author}
				</label>
			{/each}
		</fieldset>
		<ol class="preview">
			{#each preview.messages as pasted, index (index)}
				<li>
					<span class="muted"
						>{pasted.author === contactAuthor ? name : 'We'} ({pasted.author}), {formatDateTime(
							pasted.sent_at
						)}</span
					>
					<div class="body">{pasted.body}</div>
				</li>
			{/each}
		</ol>
		{#if error}
			<p class="error" role="alert">{error}</p>
		{/if}
		<div class="actions">
			<button type="submit" class="primary" disabled={working || contactAuthor === null}>
				File {preview.messages.length}
				{preview.messages.length === 1 ? 'message' : 'messages'}
			</button>
			<button
				type="button"
				onclick={() => {
					preview = null;
				}}>Back</button
			>
			<button type="button" onclick={oncancel}>Cancel</button>
		</div>
	</form>
{:else}
	<form class="panel-form" onsubmit={onread}>
		<label>
			Conversation copied from Discord
			<textarea bind:value={text} required rows="10" maxlength="200000"></textarea>
		</label>
		<p class="muted">
			Select the messages in Discord, copy them and paste them here. Messages already filed are not
			filed again.
		</p>
		{#if error}
			<p class="error" role="alert">{error}</p>
		{/if}
		<div class="actions">
			<button type="submit" class="primary" disabled={working}>Read conversation</button>
			<button type="button" onclick={oncancel}>Cancel</button>
		</div>
	</form>
{/if}

<style>
	.preview {
		list-style: none;
		padding: 0;
		margin: 0.5rem 0;
		max-height: 24rem;
		overflow-y: auto;
	}

	.preview li {
		padding: 0.375rem 0;
		border-bottom: 1px solid var(--border);
	}

	.body {
		white-space: pre-wrap;
	}

	.error {
		color: var(--danger);
	}
</style>
