<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { session } from '#lib/session.svelte.ts';

	// The start page opens the organisation the user worked in last.
	$effect(() => {
		const organisationId = session.me?.active_organisation_id;
		if (organisationId) {
			void goto(resolve('/o/[organisation]', { organisation: organisationId }), {
				replaceState: true
			});
		}
	});
</script>

{#if session.me && !session.me.active_organisation_id}
	<p class="muted">You are not a member of any organisation.</p>
{/if}
