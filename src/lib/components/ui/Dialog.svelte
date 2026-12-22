<script lang="ts">
	import { onMount, type Snippet } from 'svelte';
	import { fade } from '$lib/transitions';
	import { isComposing } from '$lib/ime';

	/**
	 * A small dialog over the page. Focus moves in and returns when it
	 * closes; Escape closes only this dialog, not the view under it.
	 */
	interface Props {
		title: string;
		onclose: () => void;
		children: Snippet;
		/** Buttons, right-aligned; put the main one last. */
		actions?: Snippet;
		wide?: boolean;
	}

	let { title, onclose, children, actions, wide = false }: Props = $props();

	let box = $state<HTMLDivElement>();
	const titleId = $props.id();

	const focusable = () =>
		[...(box?.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), a[href]') ?? [])];

	onMount(() => {
		const before = document.activeElement as HTMLElement | null;
		(box?.querySelector<HTMLElement>('[data-autofocus]') ?? focusable()[0] ?? box)?.focus();
		return () => before?.focus?.();
	});

	function onkeydown(event: KeyboardEvent) {
		// The page's own keys (tabs, cards, the overlay's Escape) stay off.
		event.stopPropagation();
		if (isComposing(event)) return;
		if (event.key === 'Escape') {
			event.preventDefault();
			onclose();
		} else if (event.key === 'Tab') {
			const items = focusable();
			const edge = event.shiftKey ? items[0] : items[items.length - 1];
			if (items.length === 0 || document.activeElement === edge || document.activeElement === box) {
				event.preventDefault();
				(event.shiftKey ? items[items.length - 1] : items[0])?.focus();
			}
		}
	}
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="dialog-backdrop" onclick={(event) => { if (event.target === event.currentTarget) onclose(); }} transition:fade={{ duration: 120 }}>
	<div class="dialog" class:wide bind:this={box} role="dialog" aria-modal="true" aria-labelledby={titleId} tabindex="-1" {onkeydown}>
		<h2 class="dialog-title" id={titleId}>{title}</h2>
		<div class="dialog-body">{@render children()}</div>
		{#if actions}<div class="dialog-actions">{@render actions()}</div>{/if}
	</div>
</div>

<style>
	.dialog-backdrop {
		position: fixed;
		top: 0;
		right: 0;
		bottom: 0;
		left: 0;
		z-index: 2000;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: var(--space-lg);
		background: rgba(0, 0, 0, 0.7);
	}

	.dialog {
		width: 100%;
		max-width: 460px;
		max-height: 100%;
		overflow-y: auto;
		display: flex;
		flex-direction: column;
		gap: var(--space-lg);
		padding: var(--space-xl);
		background: var(--bg-card);
		border: 1px solid var(--border-default);
		border-radius: var(--radius-lg);
		outline: none;
	}

	.dialog.wide { max-width: 640px; }

	.dialog-title {
		font-size: 15px;
		letter-spacing: 0;
		overflow-wrap: anywhere;
	}

	.dialog-body {
		display: flex;
		flex-direction: column;
		gap: var(--space-md);
		font-size: 13px;
		color: var(--text-description);
	}

	.dialog-actions {
		display: flex;
		justify-content: flex-end;
		gap: var(--space-sm);
	}

	.dialog-actions :global(button) {
		padding: 7px 14px;
		border: 1px solid var(--border-default);
		border-radius: var(--radius-md);
		font-family: var(--font-mono);
		font-size: 11px;
		font-weight: 600;
		color: var(--text-secondary);
		text-transform: uppercase;
		letter-spacing: 0.06em;
	}

	.dialog-actions :global(button:hover) { color: var(--text-primary); border-color: var(--text-muted); }
	.dialog-actions :global(button.main) { background: var(--text-primary); border-color: var(--text-primary); color: var(--bg-base); }
	.dialog-actions :global(button.main:disabled) { opacity: 0.4; cursor: default; }
	.dialog-actions :global(button.danger) { background: var(--accent-red); border-color: var(--accent-red); color: var(--bg-base); }
</style>
