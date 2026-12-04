<script lang="ts">
	// Conversation / Timeline switch of the expanded card, first ported from
	// the owner's reference branch `feature/session-timeline-polish`
	// (`ExpandedCardOverlay.svelte`, `.header-view-switcher`). It is the first
	// row of the side column (owner, 2026-12-04), styled as underline tabs that
	// match the column's panel header rows. The tabs show no message or event
	// count (the header already says how many messages); only the Timeline tab
	// shows the failed events' count, in red, when there are any. The
	// accessible names keep every count.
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

	let conversationTab = $state<HTMLButtonElement>();
	let timelineTab = $state<HTMLButtonElement>();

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
	role="tablist"
	aria-label="Session preview mode"
	aria-orientation="horizontal"
	tabindex="-1"
	onkeydown={handleKeydown}
>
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
		<span class="view-label">Conversation</span>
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
		<span class="view-label">Timeline</span>
		<!-- The tab's accessible name says every count: `Timeline, 11 events, 2 errors`. -->
		{#if errorCount > 0}
			<span class="view-count error" aria-hidden="true" title={countLabel(errorCount, 'error', 'errors')}>{errorCount}</span>
		{/if}
	</button>
</div>

<style>
	/* Underline tabs. Size, letter-spacing and case follow the column's panel
	   header rows (`.panel-header` / `.panel-title` in ExpandedCardOverlay);
	   the row's padding and bottom border come from its wrapper there. */
	.view-switcher {
		display: flex;
		width: 100%;
		min-width: 0;
		align-items: stretch;
	}

	.view-switcher button {
		position: relative;
		flex: 1 1 0;
		min-width: 0;
		display: flex;
		align-items: center;
		justify-content: center;
		gap: var(--space-sm);
		padding: var(--space-sm) 0;
		background: none;
		border: none;
		cursor: pointer;
		font-family: var(--font-pixel);
		font-size: 12px;
		text-transform: uppercase;
		letter-spacing: 0.1em;
		color: var(--text-muted);
		white-space: nowrap;
		transition: color var(--transition-fast), background var(--transition-fast);
	}

	.view-switcher button:hover {
		color: var(--text-secondary);
		background: color-mix(in srgb, var(--text-muted) 6%, transparent);
	}

	.view-switcher button.active {
		color: var(--text-primary);
	}

	/* The selected tab's 2px underline sits on the row's bottom border. */
	.view-switcher button.active::after {
		content: '';
		position: absolute;
		left: 0;
		right: 0;
		bottom: -1px;
		height: 2px;
		background: var(--text-primary);
	}

	.view-switcher button:focus-visible {
		outline: 1px solid var(--border-focus);
		outline-offset: -1px;
	}

	.view-label {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.view-count {
		font-family: var(--font-mono);
		font-size: 11px;
		letter-spacing: 0;
		font-variant-numeric: tabular-nums;
	}

	.view-count.error {
		color: var(--accent-red);
	}
</style>
