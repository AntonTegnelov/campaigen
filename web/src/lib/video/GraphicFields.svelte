<script lang="ts">
	import type { Graphic } from '#lib/api/generated/Graphic.ts';
	import type { Labelled } from '#lib/api/generated/Labelled.ts';

	interface Props {
		graphic: Graphic;
		onchange: (graphic: Graphic) => void;
	}

	let { graphic, onchange }: Props = $props();

	const kinds: Record<Graphic['kind'], string> = {
		title: 'A title',
		change: 'A number that changes',
		comparison: 'Values compared',
		curve: 'A curve over time',
		steps: 'What led to what'
	};

	/** A graphic of another kind, with what both have. */
	function become(kind: Graphic['kind']) {
		const { title } = graphic;
		const unit = 'unit' in graphic ? graphic.unit : '';
		const values = 'values' in graphic ? graphic.values : [empty(), empty()];
		switch (kind) {
			case 'title':
				onchange({ kind, title, subtitle: '' });
				break;
			case 'change':
				onchange({ kind, title, from: 0, to: 0, unit });
				break;
			case 'comparison':
			case 'curve':
				onchange({ kind, title, values, unit });
				break;
			case 'steps':
				onchange({ kind, title, steps: ['', ''] });
				break;
		}
	}

	function empty(): Labelled {
		return { label: '', value: 0 };
	}

	/** The items with the one at `place` replaced, or taken out when null. */
	function replaced<T>(items: T[], place: number, item: T | null): T[] {
		return items.flatMap((old, index) => (index === place ? (item === null ? [] : [item]) : [old]));
	}
</script>

<label>
	Kind of graphic
	<select
		value={graphic.kind}
		onchange={(event) => {
			become(event.currentTarget.value as Graphic['kind']);
		}}
	>
		{#each Object.entries(kinds) as [kind, name] (kind)}
			<option value={kind}>{name}</option>
		{/each}
	</select>
</label>
<label>
	Title of the graphic
	<input
		value={graphic.title}
		required
		maxlength="60"
		oninput={(event) => {
			onchange({ ...graphic, title: event.currentTarget.value });
		}}
	/>
</label>
{#if graphic.kind === 'title'}
	<label>
		Below it
		<input
			value={graphic.subtitle}
			maxlength="60"
			oninput={(event) => {
				onchange({ ...graphic, subtitle: event.currentTarget.value });
			}}
		/>
	</label>
{:else if graphic.kind === 'change'}
	<div class="pair">
		<label>
			From number
			<input
				type="number"
				step="any"
				required
				value={graphic.from}
				oninput={(event) => {
					onchange({ ...graphic, from: event.currentTarget.valueAsNumber });
				}}
			/>
		</label>
		<label>
			To number
			<input
				type="number"
				step="any"
				required
				value={graphic.to}
				oninput={(event) => {
					onchange({ ...graphic, to: event.currentTarget.valueAsNumber });
				}}
			/>
		</label>
	</div>
{:else if graphic.kind === 'steps'}
	{#each graphic.steps as step, place (place)}
		<label>
			Step {place + 1}
			<input
				value={step}
				required
				maxlength="60"
				oninput={(event) => {
					onchange({
						...graphic,
						steps: replaced(graphic.steps, place, event.currentTarget.value)
					});
				}}
			/>
		</label>
	{/each}
	<div class="actions">
		<button
			type="button"
			disabled={graphic.steps.length >= 5}
			onclick={() => {
				onchange({ ...graphic, steps: [...graphic.steps, ''] });
			}}>Add a step</button
		>
		<button
			type="button"
			disabled={graphic.steps.length <= 2}
			onclick={() => {
				onchange({ ...graphic, steps: graphic.steps.slice(0, -1) });
			}}>Remove the last</button
		>
	</div>
{:else}
	{#each graphic.values as value, place (place)}
		<div class="pair">
			<label>
				Name {place + 1}
				<input
					value={value.label}
					required
					maxlength="60"
					oninput={(event) => {
						onchange({
							...graphic,
							values: replaced(graphic.values, place, {
								...value,
								label: event.currentTarget.value
							})
						});
					}}
				/>
			</label>
			<label>
				Value {place + 1}
				<input
					type="number"
					step="any"
					required
					value={value.value}
					oninput={(event) => {
						onchange({
							...graphic,
							values: replaced(graphic.values, place, {
								...value,
								value: event.currentTarget.valueAsNumber
							})
						});
					}}
				/>
			</label>
		</div>
	{/each}
	<div class="actions">
		<button
			type="button"
			disabled={graphic.values.length >= (graphic.kind === 'curve' ? 12 : 6)}
			onclick={() => {
				onchange({ ...graphic, values: [...graphic.values, empty()] });
			}}>Add a value</button
		>
		<button
			type="button"
			disabled={graphic.values.length <= 2}
			onclick={() => {
				onchange({ ...graphic, values: graphic.values.slice(0, -1) });
			}}>Remove the last</button
		>
	</div>
{/if}
{#if 'unit' in graphic}
	<label>
		Unit
		<input
			value={graphic.unit}
			maxlength="12"
			oninput={(event) => {
				onchange({ ...graphic, unit: event.currentTarget.value });
			}}
		/>
	</label>
{/if}
