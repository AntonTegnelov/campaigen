<script lang="ts">
	import { page } from '$app/state';
	import { listMailboxes } from '#lib/api/client.ts';
	import type { MailboxSummary } from '#lib/api/generated/MailboxSummary.ts';

	interface Props {
		organisationId: string;
	}

	let { organisationId }: Props = $props();

	/** What the server says after the browser comes back from Google. */
	const outcomes: Record<string, { text: string; failed: boolean }> = {
		connected: { text: 'The Gmail account is connected.', failed: false },
		cancelled: { text: 'Connecting Gmail was cancelled.', failed: true },
		failed: {
			text: 'Gmail could not be connected. Grant both reading and sending mail, then try again.',
			failed: true
		},
		unavailable: { text: 'This server is not set up to connect Gmail.', failed: true }
	};

	let mailboxes: MailboxSummary[] | null = $state(null);
	let error: string | null = $state(null);

	const outcome = $derived(outcomes[page.url.searchParams.get('mailbox') ?? '']);
	const connectUrl = $derived(`/mail/connect/${organisationId}`);

	$effect(() => {
		const shown = organisationId;
		mailboxes = null;
		error = null;
		listMailboxes(shown).then(
			(loaded) => {
				if (shown === organisationId) {
					mailboxes = loaded;
				}
			},
			(cause: unknown) => {
				if (shown === organisationId) {
					error = cause instanceof Error ? cause.message : String(cause);
				}
			}
		);
	});
</script>

<section class="mailboxes" aria-label="Mailboxes">
	{#if outcome}
		<p class={outcome.failed ? 'error' : undefined} role="status">{outcome.text}</p>
	{/if}
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if mailboxes}
		{#each mailboxes as mailbox (mailbox.id)}
			<div class="mailbox">
				<span>{mailbox.address}</span>
				{#if mailbox.needs_reconnect}
					<span class="error">Gmail no longer gives access.</span>
					<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
					<a href={connectUrl} data-sveltekit-reload>Connect again</a>
				{/if}
			</div>
		{/each}
		<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
		<a class="connect" href={connectUrl} data-sveltekit-reload>
			{mailboxes.length === 0 ? 'Connect Gmail' : 'Connect another Gmail account'}
		</a>
	{/if}
</section>

<style>
	.mailboxes {
		margin-bottom: 1rem;
	}

	.mailbox {
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem 0.75rem;
		align-items: baseline;
	}

	.connect {
		display: inline-block;
		margin-top: 0.25rem;
	}

	.error {
		color: var(--danger);
	}
</style>
