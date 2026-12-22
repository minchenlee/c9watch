<script lang="ts">
	import { onMount, type Snippet } from 'svelte';
	import { fade } from '$lib/transitions';
	import { isComposing } from '$lib/ime';

	interface Props {
		children: Snippet;
		sidebar: Snippet;
		mobileNav: Snippet;
		onclose: () => void;
		sideWidth?: number;
		sideDragging?: boolean;
		layout?: HTMLDivElement;
		permission?: boolean;
		waiting?: boolean;
	}

	let {
		children, sidebar, mobileNav, onclose, sideWidth, sideDragging = false,
		layout = $bindable(), permission = false, waiting = false
	}: Props = $props();

	let navSheetOpen = $state(false);
	let backdrop = $state<HTMLDivElement>();

	// Keys go to the conversation while it is open, then back to the row or
	// card it was opened from.
	onMount(() => {
		const before = document.activeElement as HTMLElement | null;
		backdrop?.focus({ preventScroll: true });
		return () => { if (before?.isConnected) before.focus({ preventScroll: true }); };
	});
</script>

<svelte:window onkeydown={(event) => { if (event.key === 'Escape' && !event.defaultPrevented && !isComposing(event)) onclose(); }} />

<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
	class="overlay-backdrop"
	bind:this={backdrop}
	onclick={(event) => { if (event.target === event.currentTarget) onclose(); }}
	role="dialog"
	aria-modal="true"
	aria-labelledby="overlay-title"
	tabindex="-1"
	transition:fade={{ duration: 200 }}
>
	<div
		class="overlay-layout"
		class:resizable={sideWidth !== undefined}
		class:side-dragging={sideDragging}
		bind:this={layout}
		style:--overlay-side-width={sideWidth === undefined ? undefined : `${sideWidth}px`}
	>
		<div class="overlay-card" class:permission class:waiting>
			{@render children()}

			<!-- Mobile: FAB to open nav sheet -->
			<button
				type="button"
				class="nav-fab"
				class:open={navSheetOpen}
				onclick={() => navSheetOpen = !navSheetOpen}
				title="Navigation"
			>
				<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
					<line x1="3" y1="6" x2="21" y2="6" />
					<line x1="3" y1="12" x2="21" y2="12" />
					<line x1="3" y1="18" x2="21" y2="18" />
				</svg>
			</button>
		</div>

		{@render sidebar()}

		<!-- Mobile: bottom sheet nav -->
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="nav-sheet-backdrop" class:open={navSheetOpen} onclick={() => navSheetOpen = false}></div>
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="nav-sheet" class:open={navSheetOpen} onclick={() => navSheetOpen = false}>
			<div class="nav-sheet-handle">
				<div class="handle-bar"></div>
			</div>
			{@render mobileNav()}
		</div>
	</div>
</div>

<style>
	.overlay-backdrop {
		position: fixed;
		inset: 0;
		background: var(--bg-base);
		display: flex;
		align-items: stretch;
		justify-content: stretch;
		z-index: 1000;
		padding: 0;
	}

	.overlay-layout {
		display: flex;
		align-items: stretch;
		gap: 0;
		width: 100%;
		height: 100%;
		pointer-events: none; /* Allow clicks through empty layout area */
	}

	.overlay-card {
		position: relative;
		flex: 1;
		height: 100%;
		background: var(--bg-card);
		border: 0;
		display: flex;
		flex-direction: column;
		overflow: hidden;
		pointer-events: auto; /* Enable clicks on the card */
	}

	.overlay-layout.resizable {
		position: relative;
		display: block;
	}

	.resizable > .overlay-card {
		z-index: 2;
		width: calc(100% - var(--overlay-side-width));
		min-width: 0;
	}

	.overlay-layout.side-dragging,
	.overlay-layout.side-dragging :global(*) {
		cursor: col-resize !important;
		user-select: none !important;
	}

	/* Mobile bottom sheet elements — hidden on desktop */
	.nav-fab,
	.nav-sheet-backdrop,
	.nav-sheet {
		display: none;
	}

	@media (max-width: 768px) {
		.overlay-layout {
			max-width: 100%;
			height: 100vh;
			max-height: 100vh;
		}

		.overlay-card {
			border: none;
			box-shadow: none;
		}

		.resizable > .overlay-card {
			width: 100%;
		}

		/* ── FAB (Floating Action Button) ────────────── */
		.nav-fab {
			display: flex;
			align-items: center;
			justify-content: center;
			position: fixed;
			bottom: 20px;
			right: 20px;
			width: 48px;
			height: 48px;
			background: var(--bg-card);
			border: 1px solid var(--border-default);
			color: var(--text-secondary);
			z-index: 1010;
			pointer-events: auto;
			box-shadow: 0 4px 16px rgba(0, 0, 0, 0.6);
			transition: all 0.2s ease;
		}

		.nav-fab:active {
			transform: scale(0.95);
		}

		.nav-fab.open {
			background: var(--text-primary);
			color: var(--bg-base);
			border-color: var(--text-primary);
		}

		/* ── Bottom Sheet Backdrop ────────────────────── */
		.nav-sheet-backdrop {
			display: block;
			position: fixed;
			inset: 0;
			background: rgba(0, 0, 0, 0.5);
			z-index: 1020;
			pointer-events: none;
			opacity: 0;
			transition: opacity 0.25s ease;
		}

		.nav-sheet-backdrop.open {
			pointer-events: auto;
			opacity: 1;
		}

		/* ── Bottom Sheet ─────────────────────────────── */
		.nav-sheet {
			display: flex;
			flex-direction: column;
			position: fixed;
			left: 0;
			right: 0;
			bottom: 0;
			height: 55vh;
			background: var(--bg-card);
			border-top: 1px solid var(--border-default);
			z-index: 1030;
			pointer-events: auto;
			transform: translateY(100%);
			transition: transform 0.3s cubic-bezier(0.32, 0.72, 0, 1);
			overflow: hidden;
		}

		.nav-sheet.open {
			transform: translateY(0);
		}

		.nav-sheet-handle {
			display: flex;
			justify-content: center;
			padding: var(--space-md) 0 var(--space-sm);
			flex-shrink: 0;
		}

		.handle-bar {
			width: 36px;
			height: 4px;
			background: var(--border-default);
		}
	}
</style>
