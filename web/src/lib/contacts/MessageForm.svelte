<script lang="ts">
	import { untrack } from 'svelte';
	import type { Channel } from '#lib/api/generated/Channel.ts';
	import type { Direction } from '#lib/api/generated/Direction.ts';
	import type { MessageInput } from '#lib/api/generated/MessageInput.ts';
	import { channels } from '#lib/contacts.ts';

	interface Props {
		/** The channel offered first, such as the one the party is usually reached on. */
		channel: Channel;
		onsave: (input: MessageInput) => Promise<void>;
		oncancel: () => void;
	}

	let { channel: firstChannel, onsave, oncancel }: Props = $props();

	/** Now in the user's own time zone, as a `datetime-local` value. */
	function now(): string {
		const date = new Date();
		const pad = (value: number) => String(value).padStart(2, '0');
		return `${String(date.getFullYear())}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
	}

	let channel: Channel = $state(untrack(() => firstChannel));
	let direction: Direction = $state('inbound');
	let sentAt = $state(now());
	let body = $state('');
	let error: string | null = $state(null);
	let saving = $state(false);

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const sent = new Date(sentAt);
		if (Number.isNaN(sent.getTime())) {
			error = 'Enter when the message was sent.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({ channel, direction, sent_at: sent.toISOString(), body });
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<fieldset>
		<legend>Who wrote it</legend>
		<label class="choice">
			<input type="radio" bind:group={direction} value="inbound" />
			They did
		</label>
		<label class="choice">
			<input type="radio" bind:group={direction} value="outbound" />
			We did
		</label>
	</fieldset>
	<div class="pair">
		<label>
			Channel
			<select bind:value={channel}>
				{#each channels as option (option.value)}
					<option value={option.value}>{option.label}</option>
				{/each}
			</select>
		</label>
		<label>
			Sent
			<input type="datetime-local" bind:value={sentAt} required />
		</label>
	</div>
	<label>
		Message
		<textarea bind:value={body} required maxlength="20000" rows="6"></textarea>
	</label>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>Log message</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
