<script lang="ts">
	import {
		getTimeline,
		listBrands,
		moveCampaign,
		moveRelease,
		moveTask,
		orderLane,
		pinCampaign,
		pinRelease,
		pinTask
	} from '#lib/api/client.ts';
	import type { Brand } from '#lib/api/generated/Brand.ts';
	import type { BrandTimeline } from '#lib/api/generated/BrandTimeline.ts';
	import type { Campaign } from '#lib/api/generated/Campaign.ts';
	import type { Task } from '#lib/api/generated/Task.ts';
	import { platformNames } from '#lib/releases/platforms.ts';
	import { addDays, dayNumber, dragByDays, isoDate, today } from '#lib/planning/calendar.ts';
	import { describeTiming, formatDate } from '#lib/planning/timing.ts';
	import { session } from '#lib/session.svelte.ts';
	import type { PageProps } from './$types';

	let { params }: PageProps = $props();

	const DAY_WIDTH = 32;
	/** The unscheduled lane compares lengths only, so it uses a smaller scale. */
	const LANE_DAY_WIDTH = 12;
	/** How long an open-ended campaign is drawn, in days. */
	const OPEN_END_DAYS = 7;
	const MARGIN_DAYS = 3;
	const MIN_DAYS = 28;

	let brands: Brand[] = $state([]);
	let brandId: string | null = $state(null);
	let timeline = $state<BrandTimeline | null>(null);
	let busy = $state(false);
	let error: string | null = $state(null);
	let latestRequest = 0;

	/** The organisation in the URL, if the user is a member of it. */
	const organisation = $derived(
		session.me?.organisations.find((candidate) => candidate.id === params.organisation)
	);

	function message(cause: unknown): string {
		return cause instanceof Error ? cause.message : String(cause);
	}

	$effect(() => {
		if (organisation) {
			const organisationId = organisation.id;
			brands = [];
			brandId = null;
			timeline = null;
			error = null;
			listBrands(organisationId)
				.then((loaded) => {
					if (organisationId === params.organisation) {
						brands = loaded;
						brandId = loaded.length > 0 ? loaded[0].id : null;
					}
				})
				.catch((cause: unknown) => {
					error = message(cause);
				});
		}
	});

	/** Sends a request answering with the timeline; only the newest answer is shown. */
	async function request(
		action: (organisationId: string, brandId: string) => Promise<BrandTimeline>,
		isChange = true
	) {
		if (brandId === null) {
			return;
		}
		const number = ++latestRequest;
		const organisationId = params.organisation;
		const requestedBrand = brandId;
		const next = await action(organisationId, requestedBrand);
		if (organisationId !== params.organisation || requestedBrand !== brandId) {
			return;
		}
		if (number === latestRequest) {
			timeline = next;
		} else if (isChange) {
			// A newer request may have been answered from a snapshot taken before
			// this change committed; read again so the page shows both.
			refresh();
		}
	}

	function refresh() {
		request(getTimeline, false).catch((cause: unknown) => {
			error = message(cause);
		});
	}

	$effect(() => {
		if (brandId !== null) {
			timeline = null;
			error = null;
			refresh();
		}
	});

	/** Runs a change; when it fails, shows the error beside the current state. */
	function change(action: (organisationId: string, brandId: string) => Promise<BrandTimeline>) {
		busy = true;
		error = null;
		request(action)
			.catch((cause: unknown) => {
				error = message(cause);
				refresh();
			})
			.finally(() => {
				busy = false;
			});
	}

	/** Every dated campaign's span, with open-ended ones drawn a week long. */
	function span(campaign: Campaign): { first: number; last: number } | null {
		if (campaign.timing.kind !== 'dated') {
			return null;
		}
		const first = dayNumber(campaign.timing.starts_on);
		const last =
			campaign.ends_on !== null ? dayNumber(campaign.ends_on) : first + OPEN_END_DAYS - 1;
		return { first, last };
	}

	type Change = (organisationId: string) => Promise<BrandTimeline>;

	/** A task or release on the calendar. */
	interface Chip {
		id: string;
		kind: 'task' | 'release';
		campaignId: string | null;
		title: string;
		label: string;
		on: string;
		pinned: boolean;
		done: boolean;
		/** Whether it can be moved once it is not pinned. */
		movable: boolean;
		move: (on: string) => Change;
		pin: (pinned: boolean) => Change;
	}

	const chips: Chip[] = $derived([
		...(timeline?.tasks ?? []).flatMap((task): Chip[] =>
			task.due_on === null
				? []
				: [
						{
							id: task.id,
							kind: 'task',
							campaignId: task.attachment.kind === 'campaign' ? task.attachment.campaign_id : null,
							title: task.title,
							label: taskLabel(task),
							on: task.due_on,
							pinned: task.pinned,
							done: task.done,
							movable: true,
							move: (on) => (organisationId) => moveTask(organisationId, task.id, on),
							pin: (pinned) => (organisationId) => pinTask(organisationId, task.id, pinned)
						}
					]
		),
		...(timeline?.releases ?? []).flatMap((release): Chip[] => {
			if (release.due_on === null) {
				return [];
			}
			const title = `${platformNames[release.platform]}: ${release.title}`;
			const time = release.at === null ? '' : `${release.at} `;
			return [
				{
					id: release.id,
					kind: 'release',
					campaignId: release.campaign_id,
					title,
					label: `${time}${title}${release.link === null ? '' : ' (published)'}`,
					on: release.due_on,
					pinned: release.pinned,
					done: release.link !== null,
					movable: release.link === null,
					move: (on) => (organisationId) => moveRelease(organisationId, release.id, on),
					pin: (pinned) => (organisationId) => pinRelease(organisationId, release.id, pinned)
				}
			];
		})
	]);
	const tasksOffCalendar = $derived(timeline?.tasks.filter((task) => task.due_on === null) ?? []);
	const brandChips = $derived(chips.filter((chip) => chip.campaignId === null));

	/** Campaigns off the calendar that still have something due on a date. */
	const undatedCampaignsWithChips = $derived(
		[...(timeline?.lane ?? []), ...(timeline?.undated ?? [])]
			.map((entry) => ({ campaign: entry.campaign, chips: campaignChips(entry.campaign.id) }))
			.filter((row) => row.chips.length > 0)
	);

	/**
	 * Days a chip covers on the grid, estimated from its label (chips are at
	 * most 16rem wide, plus the pin button).
	 */
	function chipDays(chip: Chip): number {
		const chipWidth = Math.min(256, chip.label.length * 7.5 + 16) + 48;
		return Math.ceil(chipWidth / DAY_WIDTH);
	}

	/** Puts chips on as few rows as possible without them covering each other. */
	function stack(placed: Chip[]): Chip[][] {
		const rows: { chips: Chip[]; freeFrom: number }[] = [];
		for (const chip of placed.toSorted((a, b) => dayNumber(a.on) - dayNumber(b.on))) {
			const day = dayNumber(chip.on);
			const row = rows.find((candidate) => candidate.freeFrom <= day);
			if (row) {
				row.chips.push(chip);
				row.freeFrom = day + chipDays(chip);
			} else {
				rows.push({ chips: [chip], freeFrom: day + chipDays(chip) });
			}
		}
		return rows.map((row) => row.chips);
	}

	function campaignChips(campaignId: string): Chip[] {
		return chips.filter((chip) => chip.campaignId === campaignId);
	}

	/** The first and last day shown, covering everything on the calendar. */
	const range = $derived.by(() => {
		const days: number[] = [];
		for (const entry of timeline?.dated ?? []) {
			const campaignSpan = span(entry.campaign);
			if (campaignSpan) {
				days.push(campaignSpan.first, campaignSpan.last);
			}
			for (const phase of entry.phases) {
				if (phase.starts_on !== null) {
					days.push(dayNumber(phase.starts_on));
				}
				if (phase.ends_on !== null) {
					days.push(dayNumber(phase.ends_on));
				}
			}
		}
		days.push(...chips.map((chip) => dayNumber(chip.on)));
		const todayNumber = today();
		const first = (days.length > 0 ? Math.min(...days) : todayNumber) - MARGIN_DAYS;
		const last = Math.max(
			(days.length > 0 ? Math.max(...days) : todayNumber) + MARGIN_DAYS,
			first + MIN_DAYS - 1
		);
		return { first, last, today: todayNumber };
	});

	const calendarDays = $derived(
		Array.from({ length: range.last - range.first + 1 }, (_, index) => range.first + index)
	);

	function left(day: number): string {
		return `${String((day - range.first) * DAY_WIDTH)}px`;
	}

	function width(first: number, last: number): string {
		return `${String((last - first + 1) * DAY_WIDTH)}px`;
	}

	const dayLabel = new Intl.DateTimeFormat(undefined, { day: 'numeric' });
	const monthLabel = new Intl.DateTimeFormat(undefined, { month: 'short', year: 'numeric' });

	function labelDate(day: number): Date {
		const [year, month, date] = isoDate(day).split('-').map(Number);
		return new Date(year, month - 1, date);
	}

	function moveCampaignBy(campaign: Campaign, days: number) {
		if (campaign.timing.kind !== 'dated') {
			return;
		}
		const startsOn = addDays(campaign.timing.starts_on, days);
		change((organisationId) => moveCampaign(organisationId, campaign.id, startsOn));
	}

	function moveInLane(index: number, offset: number) {
		if (!timeline) {
			return;
		}
		const ids = timeline.lane.map((entry) => entry.campaign.id);
		const [moved] = ids.splice(index, 1);
		ids.splice(index + offset, 0, moved);
		change((organisationId, brand) => orderLane(organisationId, brand, ids));
	}

	/** The lane entry being dragged to a new place, by index. */
	let draggedLaneIndex: number | null = $state(null);

	function dropInLane(index: number) {
		if (!busy && draggedLaneIndex !== null && draggedLaneIndex !== index) {
			moveInLane(draggedLaneIndex, index - draggedLaneIndex);
		}
		draggedLaneIndex = null;
	}

	let calendar: HTMLDivElement | undefined = $state();
	/** The brand whose calendar was last scrolled into place. */
	let scrolledFor: string | null = null;

	// When a brand's timeline first shows, scroll to its first dated campaign
	// rather than leaving the view on the earliest item.
	$effect(() => {
		if (!timeline || !calendar || scrolledFor === timeline.brand.id) {
			return;
		}
		scrolledFor = timeline.brand.id;
		const firstCampaign = timeline.dated.at(0);
		const firstSpan = firstCampaign ? span(firstCampaign.campaign) : null;
		calendar.scrollLeft = firstSpan ? (firstSpan.first - range.first - 1) * DAY_WIDTH : 0;
	});

	function taskLabel(task: Task): string {
		return task.done ? `${task.title} (done)` : task.title;
	}
</script>

{#snippet pinButton(pinned: boolean, label: string, onclick: () => void)}
	<button
		type="button"
		class="pin"
		class:pinned
		aria-pressed={pinned}
		aria-label={`${pinned ? 'Unpin' : 'Pin'} ${label}`}
		title={pinned ? 'Pinned: unpin to move it' : 'Pin it where it is'}
		disabled={busy}
		{onclick}>{pinned ? 'Pinned' : 'Pin'}</button
	>
{/snippet}

{#snippet chipRows(placed: Chip[])}
	{#each stack(placed) as row, index (index)}
		<div class="lane chips">
			{#each row as chip (chip.id)}
				<div
					class="item"
					style:left={left(dayNumber(chip.on))}
					use:dragByDays={{
						dayWidth: DAY_WIDTH,
						enabled: chip.movable && !chip.pinned && !busy,
						onmove: (days) => {
							change(chip.move(addDays(chip.on, days)));
						}
					}}
				>
					<div
						class="chip"
						class:release={chip.kind === 'release'}
						class:pinned={chip.pinned}
						class:done={chip.done}
						role="button"
						tabindex="0"
						aria-label={`${chip.title}, due ${formatDate(chip.on)}. Arrow keys move it a day.`}
						title={chip.pinned
							? 'Pinned'
							: chip.movable
								? 'Drag or use the arrow keys to move it'
								: 'Published'}
					>
						{chip.label}
					</div>
					{#if chip.movable}
						{@render pinButton(chip.pinned, chip.title, () => {
							change(chip.pin(!chip.pinned));
						})}
					{/if}
				</div>
			{/each}
		</div>
	{/each}
{/snippet}

{#if !organisation}
	<p class="muted">This organisation does not exist, or you are not a member of it.</p>
{:else}
	<h1>Timeline</h1>

	{#if brands.length > 0}
		<label class="brand-choice">
			Brand
			<select bind:value={brandId}>
				{#each brands as brand (brand.id)}
					<option value={brand.id}>{brand.name}</option>
				{/each}
			</select>
		</label>
	{/if}

	{#if error}
		<p class="error" role="alert">{error}</p>
	{/if}

	{#if timeline}
		<section>
			<h2>Calendar</h2>
			<p class="muted">
				Drag a campaign, task or release to move it, or focus it and use the arrow keys. Pinned
				items stay where they are.
			</p>
			<div class="scroll" bind:this={calendar}>
				<div class="grid" style:width={width(range.first, range.last)}>
					<div class="days">
						{#each calendarDays as day (day)}
							{@const date = labelDate(day)}
							<div
								class="day"
								class:today={day === range.today}
								class:weekend={date.getDay() % 6 === 0}
							>
								{#if day === range.first || date.getDate() === 1}
									<span class="month">{monthLabel.format(date)}</span>
								{/if}
								{dayLabel.format(date)}
							</div>
						{/each}
					</div>

					{#if brandChips.length > 0}
						<div class="row-label">{timeline.brand.name}</div>
						{@render chipRows(brandChips)}
					{/if}

					{#each timeline.dated as entry (entry.campaign.id)}
						{@const campaign = entry.campaign}
						{@const campaignSpan = span(campaign)}
						{#if campaignSpan}
							<div class="lane">
								<div
									class="item"
									style:left={left(campaignSpan.first)}
									style:width={width(campaignSpan.first, campaignSpan.last)}
									use:dragByDays={{
										dayWidth: DAY_WIDTH,
										enabled: !campaign.pinned && !busy,
										onmove: (days) => {
											moveCampaignBy(campaign, days);
										}
									}}
								>
									<div
										class="bar"
										class:pinned={campaign.pinned}
										class:open-ended={campaign.ends_on === null}
										role="button"
										tabindex="0"
										aria-label={`${campaign.name}, ${describeTiming(campaign)}. Arrow keys move it a day.`}
										title={campaign.pinned ? 'Pinned' : 'Drag or use the arrow keys to move it'}
									>
										{campaign.name}
									</div>
									{@render pinButton(campaign.pinned, campaign.name, () => {
										change((organisationId) =>
											pinCampaign(organisationId, campaign.id, !campaign.pinned)
										);
									})}
								</div>
							</div>
							{#each entry.phases as phase (phase.id)}
								{#if phase.starts_on !== null}
									{@const first = dayNumber(phase.starts_on)}
									{@const last = phase.ends_on !== null ? dayNumber(phase.ends_on) : first}
									<div class="lane thin">
										<div
											class="phase"
											style:left={left(first)}
											style:width={width(first, last)}
											title={phase.name}
										>
											{phase.name}
										</div>
									</div>
								{/if}
							{/each}
							{@render chipRows(campaignChips(campaign.id))}
						{/if}
					{/each}

					{#each undatedCampaignsWithChips as row (row.campaign.id)}
						<div class="row-label">{row.campaign.name} (no date yet)</div>
						{@render chipRows(row.chips)}
					{/each}
				</div>
			</div>
		</section>

		<section>
			<h2>Not dated yet</h2>
			<p class="muted">
				Campaigns with a length but no date, in the order you plan to run them. Drag them into
				order, or use the buttons.
			</p>
			{#if timeline.lane.length === 0}
				<p class="muted">None.</p>
			{:else}
				<ol class="unscheduled">
					{#each timeline.lane as entry, index (entry.campaign.id)}
						<li
							draggable="true"
							class:dragged={draggedLaneIndex === index}
							ondragstart={(event) => {
								draggedLaneIndex = index;
								// Some browsers only start a drag that carries data.
								event.dataTransfer?.setData('text/plain', entry.campaign.id);
								if (event.dataTransfer) {
									event.dataTransfer.effectAllowed = 'move';
								}
							}}
							ondragend={() => {
								draggedLaneIndex = null;
							}}
							ondragover={(event) => {
								event.preventDefault();
							}}
							ondrop={(event) => {
								event.preventDefault();
								dropInLane(index);
							}}
						>
							<div class="lane-entry">
								<strong>{entry.campaign.name}</strong>
								<span class="muted">{describeTiming(entry.campaign)}</span>
							</div>
							{#if entry.campaign.timing.kind === 'duration_only'}
								<div
									class="lane-bar"
									style:width={`${String(entry.campaign.timing.duration_days * LANE_DAY_WIDTH)}px`}
								></div>
							{/if}
							<div class="row-actions">
								<button
									type="button"
									class="link"
									disabled={busy || index === 0}
									onclick={() => {
										moveInLane(index, -1);
									}}>Earlier</button
								>
								<button
									type="button"
									class="link"
									disabled={busy || index === timeline.lane.length - 1}
									onclick={() => {
										moveInLane(index, 1);
									}}>Later</button
								>
							</div>
						</li>
					{/each}
				</ol>
			{/if}
		</section>

		{#if timeline.undated.length > 0}
			<section>
				<h2>No date or length</h2>
				<ul class="plain">
					{#each timeline.undated as entry (entry.campaign.id)}
						<li>{entry.campaign.name}</li>
					{/each}
				</ul>
			</section>
		{/if}

		{#if tasksOffCalendar.length > 0}
			<section>
				<h2>Tasks not on the calendar</h2>
				<ul class="plain">
					{#each tasksOffCalendar as task (task.id)}
						<li>
							{taskLabel(task)}
							<span class="muted"
								>{task.campaign_name ?? task.brand_name}{task.due.kind === 'campaign_day'
									? `, campaign day ${String(task.due.day)}`
									: ', not scheduled'}</span
							>
						</li>
					{/each}
				</ul>
			</section>
		{/if}
	{:else if brands.length === 0 && !error}
		<p class="muted">Add a brand on the plan first.</p>
	{/if}
{/if}

<style>
	h1 {
		margin-top: 0;
	}

	.brand-choice {
		display: inline-flex;
		gap: 0.5rem;
		align-items: center;
	}

	section {
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
		padding: 1rem;
		margin-top: 1.5rem;
	}

	h2 {
		margin: 0;
		font-size: 1.25rem;
	}

	section > .muted {
		margin-top: 0.25rem;
	}

	.scroll {
		overflow-x: auto;
		margin-top: 0.75rem;
	}

	.grid {
		position: relative;
	}

	.days {
		display: flex;
		border-bottom: 1px solid var(--border);
	}

	.day {
		position: relative;
		flex: 0 0 32px;
		padding-top: 1.25rem;
		text-align: center;
		font-size: 0.75rem;
		color: var(--muted);
	}

	.day.weekend {
		background: color-mix(in srgb, var(--border) 35%, transparent);
	}

	.day.today {
		color: var(--text);
		font-weight: 600;
	}

	.month {
		position: absolute;
		top: 0;
		left: 0.25rem;
		white-space: nowrap;
		color: var(--text);
	}

	.row-label {
		position: sticky;
		left: 0;
		width: max-content;
		margin-top: 0.5rem;
		font-size: 0.875rem;
		color: var(--muted);
	}

	.lane {
		position: relative;
		height: 2.25rem;
		margin-top: 0.25rem;
	}

	.lane.thin {
		height: 1.25rem;
		margin-top: 0.125rem;
	}

	.lane.chips {
		height: 1.75rem;
	}

	.item {
		position: absolute;
		top: 0;
		display: flex;
		align-items: center;
		gap: 0.25rem;
		touch-action: none;
		user-select: none;
	}

	.bar,
	.chip {
		display: block;
		box-sizing: border-box;
		cursor: grab;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.bar {
		flex: 1;
		min-width: 0;
		height: 2.25rem;
		line-height: 2.25rem;
		padding: 0 0.375rem;
		border-radius: 0.375rem;
		background: var(--accent);
		color: var(--accent-text);
	}

	.bar.open-ended {
		mask-image: linear-gradient(to right, black 70%, transparent);
	}

	.chip {
		height: 1.75rem;
		line-height: 1.625rem;
		padding: 0 0.25rem 0 0.375rem;
		border: 1px solid var(--border);
		border-radius: 999px;
		background: var(--surface);
		max-width: 16rem;
		white-space: nowrap;
		font-size: 0.8125rem;
	}

	.chip.release {
		border-color: var(--accent);
	}

	.chip.done {
		text-decoration: line-through;
		color: var(--muted);
	}

	.bar.pinned,
	.chip.pinned {
		cursor: default;
		outline: 2px solid var(--text);
		outline-offset: -2px;
	}

	.bar:focus-visible,
	.chip:focus-visible {
		outline: 3px solid var(--focus, var(--text));
	}

	:global(.dragging) {
		cursor: grabbing;
		opacity: 0.8;
		z-index: 1;
	}

	.pin {
		flex: none;
		padding: 0 0.375rem;
		font-size: 0.6875rem;
		line-height: 1.25rem;
		border-radius: 999px;
		cursor: pointer;
	}

	.phase {
		position: absolute;
		top: 0;
		height: 1.25rem;
		padding: 0 0.375rem;
		box-sizing: border-box;
		border-radius: 0.25rem;
		background: color-mix(in srgb, var(--accent) 25%, transparent);
		font-size: 0.75rem;
		line-height: 1.25rem;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.unscheduled {
		list-style: none;
		padding: 0;
		margin: 0.75rem 0 0;
	}

	.unscheduled li {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.5rem 1rem;
		padding: 0.5rem 0;
		border-bottom: 1px solid var(--border);
		cursor: grab;
	}

	.unscheduled li:last-child {
		border-bottom: none;
	}

	.unscheduled li.dragged {
		opacity: 0.5;
	}

	.lane-entry {
		display: flex;
		flex-direction: column;
		min-width: 10rem;
	}

	.lane-bar {
		height: 0.75rem;
		max-width: 100%;
		border-radius: 0.25rem;
		background: var(--accent);
		opacity: 0.6;
	}

	.row-actions {
		display: flex;
		gap: 0.75rem;
		margin-left: auto;
	}

	.plain {
		list-style: none;
		padding: 0;
		margin: 0.5rem 0 0;
	}

	.plain li {
		padding: 0.25rem 0;
	}

	.error {
		color: var(--danger);
	}
</style>
