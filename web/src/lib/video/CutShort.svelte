<script lang="ts">
	import { cutStillUrl } from '#lib/api/client.ts';
	import type { ShortInput } from '#lib/api/generated/ShortInput.ts';
	import type { VideoCut } from '#lib/api/generated/VideoCut.ts';
	import RenderedVideo from './RenderedVideo.svelte';
	import ShortForm from './ShortForm.svelte';

	interface Props {
		organisationId: string;
		cut: VideoCut;
		/** Whether the picture is wider than an upright one. */
		wide: boolean;
		busy: boolean;
		onload: () => void;
		onrender: (input: ShortInput) => void;
		onaccept: (shortId: string, accepted: boolean) => void;
	}

	let { organisationId, cut, wide, busy, onload, onrender, onaccept }: Props = $props();

	const stillUrl = $derived(
		cut.still_at_ms === null ? null : cutStillUrl(organisationId, cut.id, cut.still_at_ms)
	);
</script>

{#snippet form(oncancel: (() => void) | null)}
	<ShortForm
		cropAt={(cut.rendering ?? cut.short)?.crop_at ?? null}
		{stillUrl}
		{wide}
		{busy}
		{onrender}
		{oncancel}
	/>
{/snippet}

<RenderedVideo
	{organisationId}
	what="short"
	title={cut.title}
	video={cut.short}
	rendering={cut.rendering}
	{busy}
	{onload}
	{onaccept}
	{form}
/>
