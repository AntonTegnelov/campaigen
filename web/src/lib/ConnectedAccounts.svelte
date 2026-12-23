<script lang="ts">
	import { page } from '$app/state';

	/** An account the organisation connected at the service. */
	export interface ConnectedAccount {
		id: string;
		name: string;
		needs_reconnect: boolean;
	}

	interface Props {
		organisationId: string;
		/** The service's name, as members know it. */
		service: string;
		/** The server's route that starts a connection, without the organisation. */
		connectPath: string;
		/** The query parameter the server's callback reports the outcome in. */
		outcomeParameter: string;
		/** What to grant at the service's consent screen. */
		grantHint: string;
		load: (organisationId: string) => Promise<ConnectedAccount[]>;
	}

	let { organisationId, service, connectPath, outcomeParameter, grantHint, load }: Props = $props();

	/** What the server says after the browser comes back from the service. */
	const outcomes = $derived<Record<string, { text: string; failed: boolean }>>({
		connected: { text: `The ${service} account is connected.`, failed: false },
		cancelled: { text: `Connecting ${service} was cancelled.`, failed: true },
		failed: {
			text: `${service} could not be connected. ${grantHint}, then try again.`,
			failed: true
		},
		unavailable: { text: `This server is not set up to connect ${service}.`, failed: true }
	});

	let accounts: ConnectedAccount[] | null = $state(null);
	let error: string | null = $state(null);

	const outcome = $derived(outcomes[page.url.searchParams.get(outcomeParameter) ?? '']);
	const connectUrl = $derived(`${connectPath}/${organisationId}`);

	$effect(() => {
		const shown = organisationId;
		accounts = null;
		error = null;
		load(shown).then(
			(loaded) => {
				if (shown === organisationId) {
					accounts = loaded;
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

<section class="accounts" aria-label="{service} accounts">
	{#if outcome}
		<p class={outcome.failed ? 'error' : undefined} role="status">{outcome.text}</p>
	{/if}
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if accounts}
		{#each accounts as account (account.id)}
			<div class="account">
				<span>{account.name}</span>
				{#if account.needs_reconnect}
					<span class="error">{service} no longer gives access.</span>
					<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
					<a href={connectUrl} data-sveltekit-reload>Connect again</a>
				{/if}
			</div>
		{/each}
		<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
		<a class="connect" href={connectUrl} data-sveltekit-reload>
			{accounts.length === 0 ? `Connect ${service}` : `Connect another ${service} account`}
		</a>
	{/if}
</section>

<style>
	.accounts {
		margin-bottom: 1rem;
	}

	.account {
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
