<script lang="ts">
	import favicon from '#lib/assets/favicon.svg';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
	<title>Campaigen</title>
</svelte:head>

{@render children()}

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
</style>
