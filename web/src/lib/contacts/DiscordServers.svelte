<script lang="ts">
	import { page } from '$app/state';
	import { disconnectDiscordServer, getDiscordServers, setDiscordPerson } from '#lib/api/client.ts';
	import type { DiscordPerson } from '#lib/api/generated/DiscordPerson.ts';
	import type { DiscordServer } from '#lib/api/generated/DiscordServer.ts';
	import type { DiscordServersAndConversation } from '#lib/api/generated/DiscordServersAndConversation.ts';
	import type { Message } from '#lib/api/generated/Message.ts';
	import { formatDateTime } from '#lib/contacts.ts';

	interface Props {
		organisationId: string;
		partyId: string;
		/** The contact's name. */
		name: string;
		/** Called with the conversation once a change to the servers changes it. */
		onchanged: (messages: Message[]) => void;
	}

	let { organisationId, partyId, name, onchanged }: Props = $props();

	/** What the server says after the browser comes back from Discord. */
	const outcomes: Record<string, { text: string; failed: boolean }> = {
		connected: {
			text: 'The Discord server is connected. Its messages appear within a few minutes.',
			failed: false
		},
		cancelled: { text: 'Connecting Discord was cancelled.', failed: true },
		failed: {
			text: 'The Discord server could not be connected. A server can belong to one contact only.',
			failed: true
		},
		unavailable: { text: 'Campaigen is not set up to connect Discord yet.', failed: true }
	};

	let servers: DiscordServer[] | null = $state(null);
	let busy = $state(false);
	let error: string | null = $state(null);

	const outcome = $derived(outcomes[page.url.searchParams.get('discord') ?? '']);
	const connectUrl = $derived(`/discord/connect/${organisationId}/${partyId}`);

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
		servers = null;
		error = null;
		getDiscordServers(shownOrganisation, shownParty).then(
			(loaded) => {
				if (current(shownOrganisation, shownParty)) {
					servers = loaded;
				}
			},
			(cause: unknown) => {
				if (current(shownOrganisation, shownParty)) {
					error = message(cause);
				}
			}
		);
	});

	async function change(action: () => Promise<DiscordServersAndConversation>) {
		const shownOrganisation = organisationId;
		const shownParty = partyId;
		busy = true;
		error = null;
		try {
			const changed = await action();
			if (current(shownOrganisation, shownParty)) {
				servers = changed.servers;
				onchanged(changed.messages);
			}
		} catch (cause) {
			if (current(shownOrganisation, shownParty)) {
				error = message(cause);
			}
		} finally {
			busy = false;
		}
	}

	function toggle(server: DiscordServer, person: DiscordPerson) {
		void change(() =>
			setDiscordPerson(organisationId, server.id, person.user_id, { is_ours: !person.is_ours })
		);
	}

	function disconnect(server: DiscordServer) {
		if (
			confirm(
				`Disconnect "${server.name}"? The bot leaves the server, and the messages read from it are deleted here. They stay on Discord.`
			)
		) {
			void change(() => disconnectDiscordServer(organisationId, server.id));
		}
	}
</script>

<section aria-label="Discord servers">
	<h2>Discord</h2>
	{#if outcome}
		<p class={outcome.failed ? 'error' : undefined} role="status">{outcome.text}</p>
	{/if}
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	{#if servers}
		{#each servers as server (server.id)}
			<div class="server">
				<div class="server-head">
					<strong>{server.name}</strong>
					<button
						type="button"
						class="link"
						disabled={busy}
						onclick={() => {
							disconnect(server);
						}}>Disconnect</button
					>
				</div>
				{#if server.removed}
					<p class="error">
						The bot is no longer in this server.
						<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
						<a href={connectUrl} data-sveltekit-reload>Add it again</a>
					</p>
				{:else}
					<p class="muted">
						{server.read_at ? `Last read ${formatDateTime(server.read_at)}` : 'Not read yet'}
					</p>
				{/if}
				{#if server.people.length > 0}
					<fieldset disabled={busy}>
						<legend>Who is one of us?</legend>
						{#each server.people as person (person.user_id)}
							<label class="choice">
								<input
									type="checkbox"
									checked={person.is_ours}
									onchange={(event) => {
										// Shown as the server answers, so a failed change is not shown as made.
										event.currentTarget.checked = person.is_ours;
										toggle(server, person);
									}}
								/>
								{person.name}
							</label>
						{/each}
					</fieldset>
				{/if}
			</div>
		{:else}
			<p class="muted">
				Create a Discord server for {name}, invite them, and connect it here. What is written in it
				then joins the conversation below. Direct messages are pasted in instead.
			</p>
		{/each}
		<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
		<a href={connectUrl} data-sveltekit-reload>
			{servers.length === 0 ? 'Connect a Discord server' : 'Connect another Discord server'}
		</a>
	{/if}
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

	.server {
		padding-bottom: 0.75rem;
		margin-bottom: 0.75rem;
		border-bottom: 1px solid var(--border);
	}

	.server-head {
		display: flex;
		justify-content: space-between;
		gap: 0.75rem;
	}

	.server p {
		margin: 0.25rem 0 0.5rem;
	}

	.error {
		color: var(--danger);
	}
</style>
