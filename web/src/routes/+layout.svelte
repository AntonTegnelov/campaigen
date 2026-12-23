<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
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

	/** The organisation the page shows: the one in the URL, else the default. */
	const shownOrganisationId = $derived(
		page.params.organisation ?? session.me?.active_organisation_id
	);

	/** Opens another organisation and remembers it as the default for next time. */
	async function onSwitch(event: Event) {
		const organisationId = (event.currentTarget as HTMLSelectElement).value;
		try {
			session.me = await switchOrganisation(organisationId);
			await goto(resolve('/o/[organisation]', { organisation: organisationId }));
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
	<link rel="icon" href={favicon} type="image/svg+xml" />
	<title>Campaigen</title>
</svelte:head>

{#if error}
	<p class="error" role="alert">{error}</p>
{/if}

{#if session.me === null}
	<main class="sign-in">
		<h1><span class="logo"></span>Campaigen</h1>
		{#if signInMessage}
			<p class="error" role="alert">{signInMessage}</p>
		{/if}
		<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route, not a page of this app -->
		<a class="button" href="/auth/sign-in" data-sveltekit-reload>Sign in with Google</a>
	</main>
{:else if session.me}
	<header>
		<strong><span class="logo"></span>Campaigen</strong>
		{#if session.me.organisations.length > 0}
			<label>
				<span class="visually-hidden">Organisation</span>
				<select value={shownOrganisationId} onchange={onSwitch}>
					{#each session.me.organisations as organisation (organisation.id)}
						<option value={organisation.id}>{organisation.name}</option>
					{/each}
				</select>
			</label>
		{/if}
		{#if page.params.organisation}
			<nav>
				<a href={resolve('/o/[organisation]/inbox', { organisation: page.params.organisation })}
					>Inbox</a
				>
				<a href={resolve('/o/[organisation]', { organisation: page.params.organisation })}>Plan</a>
				<a href={resolve('/o/[organisation]/budget', { organisation: page.params.organisation })}
					>Budget</a
				>
				<a href={resolve('/o/[organisation]/tasks', { organisation: page.params.organisation })}
					>Tasks</a
				>
				<a href={resolve('/o/[organisation]/timeline', { organisation: page.params.organisation })}
					>Timeline</a
				>
				<a href={resolve('/o/[organisation]/contacts', { organisation: page.params.organisation })}
					>Contacts</a
				>
				<a href={resolve('/o/[organisation]/contracts', { organisation: page.params.organisation })}
					>Contracts</a
				>
				<a href={resolve('/o/[organisation]/videos', { organisation: page.params.organisation })}
					>Videos</a
				>
			</nav>
		{/if}
		<span class="spacer"></span>
		<span class="muted">{session.me.email}</span>
		<button type="button" onclick={onSignOut}>Sign out</button>
	</header>
	<main>
		{@render children()}
	</main>
{/if}

<style>
	/* The logo in the colour of the text beside it. */
	.logo {
		display: inline-block;
		width: 1.4em;
		height: 1.4em;
		margin-right: 0.35em;
		vertical-align: -0.35em;
		background: currentColor;
		mask: url('../lib/assets/logo.svg') center / contain no-repeat;
	}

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

	:global(input, select, textarea, button, .button) {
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

	:global(.panel-form) {
		display: grid;
		gap: 0.75rem;
		padding: 1rem;
		background: var(--bg);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
	}

	:global(.panel-form label) {
		display: grid;
		gap: 0.25rem;
	}

	:global(.panel-form fieldset) {
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem 1rem;
		border: none;
		padding: 0;
		margin: 0;
	}

	:global(.panel-form legend) {
		padding: 0;
		margin-bottom: 0.25rem;
	}

	:global(.panel-form label.choice) {
		display: flex;
		align-items: center;
		gap: 0.375rem;
	}

	:global(.panel-form .pair) {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr));
		gap: 0.75rem;
	}

	:global(.panel-form .actions) {
		display: flex;
		gap: 0.5rem;
	}

	:global(.panel-form .error) {
		color: var(--danger);
		margin: 0;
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

	nav {
		display: flex;
		gap: 1rem;
	}

	nav a {
		color: var(--text);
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
