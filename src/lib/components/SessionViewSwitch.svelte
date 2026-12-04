<script lang="ts">
	// Conversation / Timeline switch of the expanded card, ported from the
	// owner's reference branch `feature/session-timeline-polish`
	// (`ExpandedCardOverlay.svelte`, `.header-view-switcher`). Here it is the
	// first row of the side column (owner, 2026-12-04), full width, two equal
	// tabs.
	import { tick } from 'svelte';
	import type { PreviewView } from '$lib/session-timeline-view.svelte';
	import { countLabel } from '$lib/timeline';

	interface Props {
		view: PreviewView;
		messageCount: number;
		eventCount: number;
		errorCount: number;
		onselect: (view: PreviewView) => void;
	}

	let { view, messageCount, eventCount, errorCount, onselect }: Props = $props();

	let conversationLabel = $derived(`Conversation, ${countLabel(messageCount, 'message', 'messages')}`);
	let timelineLabel = $derived(
		[
			'Timeline',
			countLabel(eventCount, 'event', 'events'),
			...(errorCount > 0 ? [countLabel(errorCount, 'error', 'errors')] : [])
		].join(', ')
	);

	let root = $state<HTMLDivElement>();
	let conversationTab = $state<HTMLButtonElement>();
	let timelineTab = $state<HTMLButtonElement>();
	let highlight = $state({ x: 2, w: 0 });
	let highlightReady = $state(false);
	let highlightAnimating = $state(false);
	let highlightTimer = 0;
	let shownView: PreviewView | null = null;

	function moveHighlight(animate: boolean) {
		const button = view === 'timeline' ? timelineTab : conversationTab;
		if (!root || !button) return;
		const rootBox = root.getBoundingClientRect();
		const buttonBox = button.getBoundingClientRect();
		const next = { x: buttonBox.left - rootBox.left, w: buttonBox.width };
		if (!animate && highlightAnimating) return;
		const shouldAnimate = animate && highlight.w > 0 && highlightReady;
		if (!highlightReady && next.w > 0) {
			tick().then(() => {
				highlightReady = true;
			});
		}
		if (shouldAnimate) {
			highlightAnimating = true;
			requestAnimationFrame(() => {
				highlight = next;
				clearTimeout(highlightTimer);
				highlightTimer = window.setTimeout(() => {
					highlightAnimating = false;
				}, 340);
			});
			return;
		}
		highlightAnimating = false;
		highlight = next;
	}

	$effect(() => {
		const current = view;
		void messageCount;
		void eventCount;
		void errorCount;
		const animate = shownView !== null && shownView !== current;
		shownView = current;
		tick().then(() => moveHighlight(animate));
	});

	$effect(() => {
		const element = root;
		if (!element || typeof ResizeObserver === 'undefined') return;
		const observer = new ResizeObserver(() => moveHighlight(false));
		observer.observe(element);
		return () => {
			observer.disconnect();
			clearTimeout(highlightTimer);
		};
	});

	function handleKeydown(event: KeyboardEvent) {
		if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
		event.preventDefault();
		const next = view === 'conversation' ? 'timeline' : 'conversation';
		onselect(next);
		tick().then(() => (next === 'timeline' ? timelineTab : conversationTab)?.focus());
	}
</script>

<div
	class="view-switcher"
	bind:this={root}
	role="tablist"
	aria-label="Session preview mode"
	aria-orientation="horizontal"
	tabindex="-1"
	onkeydown={handleKeydown}
>
	<span
		class="view-highlight"
		class:is-animating={highlightAnimating}
		style={`transform:translateX(${highlight.x}px);width:${highlight.w}px`}
		aria-hidden="true"
	></span>
	<button
		id="session-tab-conversation"
		bind:this={conversationTab}
		type="button"
		role="tab"
		aria-label={conversationLabel}
		aria-selected={view === 'conversation'}
		aria-controls="session-preview-panel"
		tabindex={view === 'conversation' ? 0 : -1}
		class:active={view === 'conversation'}
		onclick={() => onselect('conversation')}
	>
		<span>Conversation</span>
		<span class="view-counts"><span class="view-count" aria-hidden="true">{messageCount}</span></span>
	</button>
	<button
		id="session-tab-timeline"
		bind:this={timelineTab}
		type="button"
		role="tab"
		aria-label={timelineLabel}
		aria-selected={view === 'timeline'}
		aria-controls="session-preview-panel"
		tabindex={view === 'timeline' ? 0 : -1}
		class:active={view === 'timeline'}
		onclick={() => onselect('timeline')}
	>
		<span>Timeline</span>
		<!-- The tab's accessible name says both counts: `Timeline, 11 events, 2 errors`. -->
		<span class="view-counts">
			<span class="view-count" aria-hidden="true" title={countLabel(eventCount, 'event', 'events')}>{eventCount}</span>
			{#if errorCount > 0}
				<span class="view-count error" aria-hidden="true" title={countLabel(errorCount, 'error', 'errors')}>{errorCount}</span>
			{/if}
		</span>
	</button>
</div>

<style>
	.view-switcher {
		position: relative;
		display: flex;
		width: 100%;
		min-width: 0;
		align-items: stretch;
		gap: 0;
		padding: 2px;
		border: 1px solid var(--border-muted);
		background: var(--bg-base);
	}

	.view-highlight {
		position: absolute;
		top: 2px;
		left: 0;
		height: calc(100% - 4px);
		background: var(--bg-elevated);
		box-shadow: inset 0 0 0 1px var(--border-default);
		pointer-events: none;
	}

	.view-highlight.is-animating {
		transition: transform 320ms cubic-bezier(0.16, 1, 0.3, 1), width 320ms cubic-bezier(0.16, 1, 0.3, 1);
	}

	.view-switcher button {
		position: relative;
		z-index: 1;
		flex: 1 1 0;
		min-width: 0;
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		align-content: center;
		justify-content: center;
		column-gap: var(--space-sm);
		row-gap: 0;
		min-height: 26px;
		padding: 0 10px;
		background: transparent;
		font-family: var(--font-mono);
		font-size: 10px;
		letter-spacing: 0.06em;
		color: var(--text-secondary);
		text-transform: uppercase;
		white-space: nowrap;
		transition: color var(--transition-fast);
	}

	.view-switcher button:hover,
	.view-switcher button.active {
		color: var(--text-primary);
	}

	/* A tab too narrow for its label and counts (the column at its minimum
	   width, large counts) puts the counts, kept together, on a second line. */
	.view-counts {
		display: inline-flex;
		gap: var(--space-sm);
	}

	.view-count {
		font-size: 9px;
		color: var(--text-muted);
		font-variant-numeric: tabular-nums;
	}

	.view-count.error {
		color: var(--accent-red);
	}

	@media (prefers-reduced-motion: reduce) {
		.view-highlight,
		.view-highlight.is-animating {
			transition: none;
		}
	}
</style>
