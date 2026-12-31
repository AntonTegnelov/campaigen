import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

// The dev server forwards API and sign-in requests to a locally running
// campaigen-server, so the web app talks to the same origin as in production.
const server = 'http://localhost:8080';

export default defineConfig({
	plugins: [
		sveltekit({
			compilerOptions: {
				// Force runes mode for the project, except for libraries. Can be removed in svelte 6.
				runes: ({ filename }) =>
					filename.split(/[/\\]/).includes('node_modules') ? undefined : true
			},
			// A single-page app: the server serves index.html for every
			// path that is not a built file.
			adapter: adapter({ fallback: 'index.html' })
		})
	],
	server: {
		proxy: {
			'/api': server,
			'/auth': server,
			'/mail': server,
			'/twitch': server,
			'/discord': server,
			'/ads': server
		}
	}
});
