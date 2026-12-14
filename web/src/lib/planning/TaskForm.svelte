<script lang="ts">
	import { untrack } from 'svelte';
	import { getCampaign } from '#lib/api/client.ts';
	import type { Attachment } from '#lib/api/generated/Attachment.ts';
	import type { Brand } from '#lib/api/generated/Brand.ts';
	import type { Campaign } from '#lib/api/generated/Campaign.ts';
	import type { CampaignDetail } from '#lib/api/generated/CampaignDetail.ts';
	import type { Due } from '#lib/api/generated/Due.ts';
	import type { Member } from '#lib/api/generated/Member.ts';
	import type { Task } from '#lib/api/generated/Task.ts';
	import type { TaskInput } from '#lib/api/generated/TaskInput.ts';
	import { nonBlank } from '#lib/text.ts';

	interface Props {
		organisationId: string;
		brands: Brand[];
		campaigns: Campaign[];
		members: Member[];
		/** The task being edited; absent when adding a new one. */
		task?: Task;
		onsave: (input: TaskInput) => Promise<void>;
		oncancel: () => void;
	}

	let { organisationId, brands, campaigns, members, task, onsave, oncancel }: Props = $props();

	// The form edits a copy taken when it opens; later prop changes do not reset it.
	const start = untrack(() => task);

	function attachmentKey(attachment: Attachment): string {
		return attachment.kind === 'brand'
			? `brand:${attachment.brand_id}`
			: `campaign:${attachment.campaign_id}`;
	}

	let attachedTo = $state(start ? attachmentKey(start.attachment) : '');
	let phaseId = $state(
		start?.attachment.kind === 'campaign' ? (start.attachment.phase_id ?? '') : ''
	);
	let groupId = $state(
		start?.attachment.kind === 'campaign' ? (start.attachment.group_id ?? '') : ''
	);
	let title = $state(start?.title ?? '');
	let notes = $state(start?.notes ?? '');
	let dueKind: Due['kind'] = $state(start?.due.kind ?? 'unscheduled');
	let dueOn = $state(start?.due.kind === 'date' ? start.due.on : '');
	let dueDay: number | null = $state(start?.due.kind === 'campaign_day' ? start.due.day : null);
	let assigneeId = $state(start?.assignee?.user_id ?? '');
	let error: string | null = $state(null);
	let saving = $state(false);

	const campaignId = $derived(
		attachedTo.startsWith('campaign:') ? attachedTo.slice('campaign:'.length) : null
	);

	/** The chosen campaign's phases and groups, once loaded. */
	let detail: CampaignDetail | null = $state(null);

	$effect(() => {
		const id = campaignId;
		detail = null;
		error = null;
		if (id === null) {
			return;
		}
		getCampaign(organisationId, id)
			.then((loaded) => {
				if (campaignId === id) {
					detail = loaded;
				}
			})
			.catch((cause: unknown) => {
				if (campaignId === id) {
					error = cause instanceof Error ? cause.message : String(cause);
				}
			});
	});

	function onAttachedToChange() {
		phaseId = '';
		groupId = '';
		if (campaignId === null && dueKind === 'campaign_day') {
			dueKind = 'unscheduled';
		}
	}

	function attachment(): Attachment | null {
		if (campaignId !== null) {
			return {
				kind: 'campaign',
				campaign_id: campaignId,
				phase_id: phaseId === '' ? null : phaseId,
				group_id: groupId === '' ? null : groupId
			};
		}
		if (attachedTo.startsWith('brand:')) {
			return { kind: 'brand', brand_id: attachedTo.slice('brand:'.length) };
		}
		return null;
	}

	function due(): Due | null {
		switch (dueKind) {
			case 'unscheduled':
				return { kind: 'unscheduled' };
			case 'date':
				return dueOn === '' ? null : { kind: 'date', on: dueOn };
			case 'campaign_day':
				return dueDay !== null && Number.isInteger(dueDay) && dueDay >= 1 && dueDay <= 65535
					? { kind: 'campaign_day', day: dueDay }
					: null;
		}
	}

	async function onsubmit(event: SubmitEvent) {
		event.preventDefault();
		const chosenAttachment = attachment();
		const chosenDue = due();
		if (chosenAttachment === null) {
			error = 'Choose the brand or campaign the task is for.';
			return;
		}
		if (chosenDue === null) {
			error = 'Enter when the task is due.';
			return;
		}
		saving = true;
		error = null;
		try {
			await onsave({
				attachment: chosenAttachment,
				title,
				notes,
				due: chosenDue,
				assignee_id: assigneeId === '' ? null : assigneeId
			});
		} catch (cause) {
			error = cause instanceof Error ? cause.message : String(cause);
		} finally {
			saving = false;
		}
	}
</script>

<form class="panel-form" {onsubmit}>
	<label>
		Task
		<input bind:value={title} required maxlength="200" pattern={nonBlank} />
	</label>
	<label>
		For
		<select bind:value={attachedTo} onchange={onAttachedToChange} required>
			<option value="" disabled>Choose a brand or campaign</option>
			{#each brands as brand (brand.id)}
				<option value={`brand:${brand.id}`}>{brand.name}</option>
				{#each campaigns.filter((campaign) => campaign.brand_id === brand.id) as campaign (campaign.id)}
					<option value={`campaign:${campaign.id}`}>{brand.name} / {campaign.name}</option>
				{/each}
			{/each}
		</select>
	</label>
	{#if detail && (detail.phases.length > 0 || detail.groups.length > 0)}
		<div class="pair">
			<label>
				Phase
				<select bind:value={phaseId}>
					<option value="">None</option>
					{#each detail.phases as phase (phase.id)}
						<option value={phase.id}>{phase.name}</option>
					{/each}
				</select>
			</label>
			<label>
				Group
				<select bind:value={groupId}>
					<option value="">None</option>
					{#each detail.groups as group (group.id)}
						<option value={group.id}>{group.name}</option>
					{/each}
				</select>
			</label>
		</div>
	{/if}
	<div class="pair">
		<label>
			Due
			<select bind:value={dueKind}>
				<option value="unscheduled">Not scheduled</option>
				<option value="date">On a date</option>
				{#if campaignId !== null}
					<option value="campaign_day">On a campaign day</option>
				{/if}
			</select>
		</label>
		{#if dueKind === 'date'}
			<label>
				Date
				<input type="date" bind:value={dueOn} required min="2000-01-01" max="2200-12-31" />
			</label>
		{:else if dueKind === 'campaign_day'}
			<label>
				Campaign day
				<input type="number" bind:value={dueDay} required min="1" max="65535" />
			</label>
		{/if}
	</div>
	<label>
		Assigned to
		<select bind:value={assigneeId}>
			<option value="">Nobody</option>
			{#each members as member (member.user_id)}
				<option value={member.user_id}>{member.email}</option>
			{/each}
		</select>
	</label>
	<label>
		Notes
		<textarea bind:value={notes} maxlength="2000" rows="3"></textarea>
	</label>
	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}
	<div class="actions">
		<button type="submit" class="primary" disabled={saving}>{task ? 'Save' : 'Add task'}</button>
		<button type="button" onclick={oncancel}>Cancel</button>
	</div>
</form>
