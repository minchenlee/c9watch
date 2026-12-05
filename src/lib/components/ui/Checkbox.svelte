<script lang="ts">
	/**
	 * The app's checkbox. A real <input type="checkbox"> (so labels, Space,
	 * forms and screen readers work as usual) drawn as a square: sharp
	 * corners, 1px border, white fill with a black tick when checked.
	 */
	import type { HTMLInputAttributes } from 'svelte/elements';

	type Props = Omit<HTMLInputAttributes, 'type'> & { checked?: boolean };

	let { checked = $bindable(false), ...rest }: Props = $props();
</script>

<input type="checkbox" class="c9-checkbox" bind:checked {...rest} />

<style>
	.c9-checkbox {
		appearance: none;
		-webkit-appearance: none;
		flex-shrink: 0;
		display: inline-grid;
		place-content: center;
		width: 16px;
		height: 16px;
		margin: 0;
		border: 1px solid var(--text-muted);
		border-radius: 0;
		background: transparent;
		cursor: pointer;
		transition: background-color var(--transition-fast), border-color var(--transition-fast);
	}

	.c9-checkbox::after {
		content: '';
		width: 10px;
		height: 8px;
		background: var(--bg-base);
		clip-path: polygon(0 50%, 15% 35%, 38% 62%, 85% 0, 100% 15%, 38% 92%);
		visibility: hidden;
	}

	.c9-checkbox:hover {
		border-color: var(--text-primary);
	}

	.c9-checkbox:checked {
		border-color: var(--text-primary);
		background: var(--text-primary);
	}

	.c9-checkbox:checked::after {
		visibility: visible;
	}

	.c9-checkbox:focus-visible {
		outline: 1px solid var(--border-focus);
		outline-offset: 2px;
	}

	.c9-checkbox:disabled {
		border-color: var(--border-default);
		background: transparent;
		cursor: not-allowed;
	}

	.c9-checkbox:disabled:checked {
		background: var(--border-default);
	}

	@media (prefers-reduced-motion: reduce) {
		.c9-checkbox {
			transition: none;
		}
	}
</style>
