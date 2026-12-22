<script lang="ts">
	import { isComposing } from '$lib/ime';

	/** A view's find box. ⌘F and `/` focus the one marked `data-find-input`. */
	interface Props {
		value: string;
		placeholder: string;
		label: string;
	}

	let { value = $bindable(), placeholder, label }: Props = $props();
	let input = $state<HTMLInputElement>();

	function onkeydown(event: KeyboardEvent) {
		if (event.key !== 'Escape' || isComposing(event)) return;
		event.preventDefault();
		event.stopPropagation();
		if (value) value = '';
		else input?.blur();
	}
</script>

<div class="find-box" class:filled={!!value}>
	<input bind:this={input} bind:value type="text" data-find-input {placeholder} aria-label={label} {onkeydown} />
	{#if value}
		<button type="button" aria-label="Clear" title="Clear (Esc)" onclick={() => { value = ''; input?.focus(); }}>✕</button>
	{/if}
</div>

<style>
	.find-box {
		display: flex;
		align-items: center;
		width: 190px;
		height: 34px;
		flex-shrink: 1;
		min-width: 64px;
		border: 1px solid var(--border-default);
		border-radius: var(--radius-md);
	}

	@media (max-width: 1000px) {
		.find-box { width: 110px; }
	}

	.find-box:focus-within, .find-box.filled { border-color: var(--text-muted); }
	input { flex: 1; min-width: 0; height: 100%; padding: 0 10px; border: none; outline: none; font-family: var(--font-mono); font-size: 12px; }
	input:focus-visible { outline: none; }
	input::placeholder { color: var(--text-muted); }
	button { width: 28px; height: 100%; font-size: 11px; color: var(--text-secondary); }
	button:hover { color: var(--text-primary); }
</style>
