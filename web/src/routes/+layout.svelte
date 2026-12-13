<script lang="ts">
	import { page } from '$app/state';
	import favicon from '#lib/assets/favicon.svg';
	import { fetchMe, signOut, switchOrganisation } from '#lib/api/client.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	const signInMessages: Record<string, string> = {
		denied:
			'This Google account has no access to any organisation. Ask a member of your organisation to add you.',
		failed: 'Sign-in did not complete. Please try again.'
	};

	let error: string | null = $state(null);

	const signInMessage = $derived(signInMessages[page.url.searchParams.get('sign_in') ?? '']);

	async function load() {
		try {
			session.me = await fetchMe();
		} catch (cause) {
			error = String(cause);
		}
	}

	async function onSwitch(event: Event) {
		const organisationId = (event.currentTarget as HTMLSelectElement).value;
		try {
			session.me = await switchOrganisation(organisationId);
		} catch (cause) {
			error = String(cause);
		}
	}

	async function onSignOut() {
		try {
			await signOut();
			session.me = null;
		} catch (cause) {
			error = String(cause);
		}
	}

	void load();
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
	<title>Campaigen</title>
</svelte:head>

{#if error}
	<p class="error" role="alert">{error}</p>
{/if}

{#if session.me === null}
	<main class="sign-in">
		<h1>Campaigen</h1>
		{#if signInMessage}
			<p class="error" role="alert">{signInMessage}</p>
		{/if}
		<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
		<a class="button" href="/auth/sign-in" data-sveltekit-reload>Sign in with Google</a>
	</main>
{:else if session.me}
	<header>
		<strong>Campaigen</strong>
		{#if session.me.organisations.length > 0}
			<label>
				<span class="visually-hidden">Organisation</span>
				<select value={session.me.active_organisation_id} onchange={onSwitch}>
					{#each session.me.organisations as organisation (organisation.id)}
						<option value={organisation.id}>{organisation.name}</option>
					{/each}
				</select>
			</label>
		{/if}
		<span class="spacer"></span>
		<span class="muted">{session.me.email}</span>
		<button type="button" onclick={onSignOut}>Sign out</button>
	</header>
	<main>
		{#if session.me.active_organisation_id}
			{@render children()}
		{:else}
			<p class="muted">You are no longer a member of any organisation.</p>
		{/if}
	</main>
{/if}

<style>
	:global(:root) {
		--bg: #f6f6f4;
		--surface: #ffffff;
		--text: #1d1d1b;
		--muted: #66665f;
		--border: #deded8;
		--accent: #3b5bdb;
		--accent-text: #ffffff;
		--danger: #b42318;
		color-scheme: light dark;
	}

	@media (prefers-color-scheme: dark) {
		:global(:root) {
			--bg: #151514;
			--surface: #1f1f1d;
			--text: #ececea;
			--muted: #a3a39c;
			--border: #34342f;
			--accent: #7c94f5;
			--accent-text: #10131f;
			--danger: #f97066;
		}
	}

	:global(body) {
		margin: 0;
		background: var(--bg);
		color: var(--text);
		font-family: system-ui, sans-serif;
		line-height: 1.5;
	}

	:global(input, select, button, .button) {
		font: inherit;
		color: var(--text);
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.375rem;
		padding: 0.375rem 0.75rem;
	}

	:global(input[type='radio']) {
		padding: 0;
	}

	:global(button, .button) {
		cursor: pointer;
	}

	:global(button:disabled) {
		cursor: default;
		opacity: 0.6;
	}

	:global(button.primary, .button) {
		background: var(--accent);
		color: var(--accent-text);
		border-color: var(--accent);
	}

	:global(button.link) {
		background: none;
		border: none;
		padding: 0;
		color: var(--muted);
		text-decoration: underline;
	}

	:global(.muted) {
		color: var(--muted);
	}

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

	.error {
		color: var(--danger);
		max-width: 30rem;
		margin: 0 auto;
		padding: 0 1rem;
	}

	.button {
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
