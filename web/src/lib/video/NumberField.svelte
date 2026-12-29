<script lang="ts">
	import { untrack } from 'svelte';

	interface Props {
		label: string;
		/** What it holds at first. */
		value: number;
		min?: number;
		/** Told of each number typed, and not of what is no number yet, such as "-". */
		onchange: (value: number) => void;
	}

	let { label, value, min, onchange }: Props = $props();

	// What is typed stays as it is: writing the number back would take a lone "-" away.
	let typed = $state(untrack(() => value));
</script>

<label>
	{label}
	<input
		type="number"
		step="any"
		required
		{min}
		bind:value={typed}
		oninput={(event) => {
			const number = event.currentTarget.valueAsNumber;
			if (!Number.isNaN(number)) {
				onchange(number);
			}
		}}
	/>
</label>
