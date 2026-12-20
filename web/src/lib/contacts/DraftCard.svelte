<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { DraftStatus } from '#lib/api/generated/DraftStatus.ts';
	import { draftStatusLabels, sendLabels } from '#lib/contacts.ts';

	interface Props {
		status: DraftStatus;
		/** Who it goes to and from, and who wrote it. */
		heading: Snippet;
		subject?: string;
		body: string;
		failure: string | null;
		busy: boolean;
		onsend: () => void;
		onedit: () => void;
		ondelete: () => void;
	}

	let { status, heading, subject, body, failure, busy, onsend, onedit, ondelete }: Props = $props();
</script>

<div class="draft">
	<span class="muted">{draftStatusLabels[status]}: {@render heading()}</span>
	{#if subject}
		<strong class="subject">{subject}</strong>
	{/if}
	<div class="body">{body}</div>
	{#if failure}
		<p class="error">{failure}</p>
	{/if}
	<div class="actions">
		{#if status !== 'sending'}
			<button type="button" class="primary" disabled={busy} onclick={onsend}
				>{sendLabels[status]}</button
			>
			<button type="button" disabled={busy} onclick={onedit}>Edit</button>
		{/if}
		<button type="button" disabled={busy} onclick={ondelete}>Delete</button>
	</div>
</div>

<style>
	.draft {
		padding: 0.75rem 0;
		border-bottom: 1px solid var(--border);
	}

	.draft:last-child {
		border-bottom: none;
	}

	.subject {
		display: block;
		margin-bottom: 0.25rem;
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
