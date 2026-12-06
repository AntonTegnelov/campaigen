<script lang="ts">
	import { page } from '$app/state';
	import { fetchMe, signOut, switchOrganisation } from '#lib/api/client.ts';
	import type { Me } from '#lib/api/generated/Me.ts';

	const signInMessages: Record<string, string> = {
		denied:
			'This Google account has no access to any organisation. Ask a member of your organisation to add you.',
		failed: 'Sign-in did not complete. Please try again.'
	};

	let me: Me | null | undefined = $state();
	let error: string | null = $state(null);

	const signInMessage = $derived(signInMessages[page.url.searchParams.get('sign_in') ?? '']);
	const activeOrganisation = $derived(
		me?.organisations.find((organisation) => organisation.id === me?.active_organisation_id)
	);

	async function load() {
		try {
			me = await fetchMe();
		} catch (cause) {
			error = String(cause);
		}
	}

	async function onSwitch(event: Event) {
		const organisationId = (event.currentTarget as HTMLSelectElement).value;
		try {
			me = await switchOrganisation(organisationId);
		} catch (cause) {
			error = String(cause);
		}
	}

	async function onSignOut() {
		try {
			await signOut();
			me = null;
		} catch (cause) {
			error = String(cause);
		}
	}

	void load();
</script>

{#if error}
	<p class="error" role="alert">{error}</p>
{/if}

{#if me === null}
	<main class="sign-in">
		<h1>Campaigen</h1>
		{#if signInMessage}
			<p class="error" role="alert">{signInMessage}</p>
		{/if}
		<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
		<a class="button" href="/auth/sign-in" data-sveltekit-reload>Sign in with Google</a>
	</main>
{:else if me}
	<header>
		<strong>Campaigen</strong>
		{#if me.organisations.length > 0}
			<label>
				<span class="visually-hidden">Organisation</span>
				<select value={me.active_organisation_id} onchange={onSwitch}>
					{#each me.organisations as organisation (organisation.id)}
						<option value={organisation.id}>{organisation.name}</option>
					{/each}
				</select>
			</label>
		{/if}
		<span class="spacer"></span>
		<span class="muted">{me.email}</span>
		<button type="button" onclick={onSignOut}>Sign out</button>
	</header>
	<main>
		{#if activeOrganisation}
			<h1>{activeOrganisation.name}</h1>
			<p class="muted">Nothing planned yet.</p>
		{:else}
			<p class="muted">You are no longer a member of any organisation.</p>
		{/if}
	</main>
{/if}

<style>
	header {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.75rem;
		padding: 0.75rem 1rem;
		background: var(--surface);
		border-bottom: 1px solid var(--border);
	}

	main {
		padding: 1.5rem 1rem;
		max-width: 60rem;
		margin: 0 auto;
	}

	.sign-in {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 1rem;
		margin-top: 20vh;
		text-align: center;
	}

	.spacer {
		flex: 1;
	}

	.muted {
		color: var(--muted);
	}

	.error {
		color: var(--danger);
		max-width: 30rem;
		margin: 0 auto;
		padding: 0 1rem;
	}

	select,
	button,
	.button {
		font: inherit;
		color: var(--text);
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.375rem;
		padding: 0.375rem 0.75rem;
		cursor: pointer;
	}

	.button {
		background: var(--accent);
		color: var(--accent-text);
		border-color: var(--accent);
		text-decoration: none;
		padding: 0.625rem 1.25rem;
	}

	.visually-hidden {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
	}
</style>
