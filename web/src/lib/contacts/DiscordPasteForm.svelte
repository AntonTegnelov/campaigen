<script lang="ts">
	import type { DiscordFiling } from '#lib/api/generated/DiscordFiling.ts';
	import type { DiscordPaste } from '#lib/api/generated/DiscordPaste.ts';
	import type { PastePreview } from '#lib/api/generated/PastePreview.ts';
	import { formatDateTime } from '#lib/contacts.ts';

	interface Props {
		/** The contact's name. */
		name: string;
		onpreview: (paste: DiscordPaste) => Promise<PastePreview>;
		onfile: (filing: DiscordFiling) => Promise<void>;
		oncancel: () => void;
	}

	let { name, onpreview, onfile, oncancel }: Props = $props();

	let text = $state('');
	let preview: PastePreview | null = $state(null);
	let contactAuthor: string | null = $state(null);
	let error: string | null = $state(null);
	let working = $state(false);

	/** Today on the member's clock, which Discord's "Today" and "Yesterday" mean. */
	function today(): string {
		const now = new Date();
		const pad = (value: number) => String(value).padStart(2, '0');
		return `${String(now.getFullYear())}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
	}

	/**
	 * A time on the member's clock as an instant. The browser applies the
	 * UTC offset its time zone had on that date, so times from before a
	 * daylight saving change are filed correctly.
	 */
	function instant(localTime: string): string {
		return new Date(localTime).toISOString();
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
			const paste: DiscordPaste = { text, today: today() };
			preview = await onpreview(paste);
			contactAuthor = preview.contact_author;
		});
	}

	function onsubmitFile(event: SubmitEvent) {
		event.preventDefault();
		const shown = preview;
		const author = contactAuthor;
		if (shown === null || author === null) {
			return;
		}
		void run(() =>
			onfile({
				contact_author: author,
				messages: shown.messages.map((pasted) => ({
					author: pasted.author,
					sent_at: instant(pasted.local_time),
					body: pasted.body
				}))
			})
		);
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
							instant(pasted.local_time)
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
			For direct messages, which no program may read: select them in Discord, copy them and paste
			them here. Messages already filed are not filed again.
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
