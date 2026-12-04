<script lang="ts">
	import { untrack } from 'svelte';
	import { MediaQuery, SvelteSet } from 'svelte/reactivity';
	import { sessionActivity, setActivityRefresh, type SessionActivityState } from '$lib/stores/activity';
	import { flyInX } from '$lib/transitions';
	import type { Session } from '$lib/types';
	import { sessionKeyOf } from '$lib/provider';
	import {
		activitySummaryLabel,
		countEventRows,
		describeEvent,
		earlierEventsLabel,
		formatActivityClock,
		hasActivity,
		latestRows,
		timelineRows
	} from '$lib/activity-utils';

	interface Props {
		session: Session;
		/** Cascade index for the entry transition (parent owns the order). */
		transitionIndex?: number;
	}

	let { session, transitionIndex = 0 }: Props = $props();

	/** Events shown at first, and added by each "earlier events" press. */
	const PAGE = 200;
	const COLLAPSED_KEY = 'c9watch.activityPanelCollapsed';

	function readCollapsed(): boolean {
		try {
			return localStorage.getItem(COLLAPSED_KEY) !== 'false';
		} catch {
			return true;
		}
	}

	// The list starts closed: opened, it takes room from the navigation panel.
	let collapsed = $state(typeof window !== 'undefined' ? readCollapsed() : true);
	let limit = $state(PAGE);
	let scroller = $state<HTMLDivElement>();

	// The side column is hidden below this width (ExpandedCardOverlay). A panel
	// nobody can see reads nothing: it does not subscribe to the store then.
	const narrow = new MediaQuery('(max-width: 768px)', false);
	let visible = $derived(!narrow.current);

	let current = $state<SessionActivityState | null>(null);
	$effect(() => {
		if (!visible) {
			current = null;
			return;
		}
		return sessionActivity.subscribe((value) => (current = value));
	});

	// Re-reads after the session changes only while the list is open. The
	// first read, which says whether the panel shows at all, always happens.
	$effect(() => {
		setActivityRefresh(visible && !collapsed);
		return () => setActivityRefresh(false);
	});

	let key = $derived(sessionKeyOf(session));
	// The store holds one session; never show another session's timeline.
	let activity = $derived(current?.sessionKey === key ? current.activity : null);
	let shown = $derived(hasActivity(activity));
	let allRows = $derived(timelineRows(activity?.events));
	let eventCount = $derived(countEventRows(allRows));
	let page = $derived(latestRows(allRows, limit));
	let summary = $derived(activitySummaryLabel(activity?.summary));

	/** Rows whose text is cut at two lines, and rows the user opened in full. */
	const clamped = new SvelteSet<string>();
	const opened = new SvelteSet<string>();

	function toggle() {
		collapsed = !collapsed;
		try {
			localStorage.setItem(COLLAPSED_KEY, String(collapsed));
		} catch {
			/* ignore quota / private mode */
		}
	}

	function toggleRow(rowKey: string) {
		if (opened.has(rowKey)) opened.delete(rowKey);
		else opened.add(rowKey);
	}

	/** Records whether the text is cut by the two-line clamp, as the width changes. */
	function watchClamp(node: HTMLElement, rowKey: string) {
		let currentKey = rowKey;
		const measure = () => {
			if (node.scrollHeight > node.clientHeight + 1) clamped.add(currentKey);
			else clamped.delete(currentKey);
		};
		const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure);
		observer?.observe(node);
		measure();
		return {
			update(next: string) {
				clamped.delete(currentKey);
				currentKey = next;
				measure();
			},
			destroy() {
				observer?.disconnect();
				clamped.delete(currentKey);
			}
		};
	}

	$effect(() => {
		// A different session starts from the latest page again.
		void key;
		untrack(() => {
			limit = PAGE;
			opened.clear();
		});
	});

	$effect(() => {
		// Opening the list shows the latest events, which are at the end.
		if (scroller) scroller.scrollTop = scroller.scrollHeight;
	});
</script>

{#if shown && activity}
	<div class="activity-side-panel" class:collapsed in:flyInX|global={{ index: transitionIndex }}>
		<button
			type="button"
			class="panel-header"
			onclick={toggle}
			aria-expanded={!collapsed}
		>
			<span class="panel-chevron" class:rotated={collapsed}>▾</span>
			<span class="panel-title">Activity</span>
			<span class="panel-count">{eventCount}</span>
		</button>
		{#if !collapsed}
			<div class="activity-summary">{summary}</div>
			<!-- A focusable region, so the list scrolls with the keyboard too. -->
			<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
			<div class="activity-scroll" bind:this={scroller} role="region" aria-label="Activity timeline" tabindex="0">
				<ol class="activity-list">
					{#if page.hidden > 0}
						<li class="activity-more-row">
							<button type="button" class="activity-more" onclick={() => (limit += PAGE)}>
								{earlierEventsLabel(page.hidden)}
							</button>
						</li>
					{/if}
					{#each page.rows as row (row.key)}
						{#if row.type === 'turn'}
							<li class="activity-turn">
								<span class="activity-turn-name">Turn {row.number}</span>
								<time class="activity-time" datetime={row.startedAt ?? undefined}>{formatActivityClock(row.startedAt)}</time>
							</li>
						{:else}
							{@const text = describeEvent(row.event, activity.projectPath)}
							{@const isOpen = opened.has(row.key)}
							{@const expandable = isOpen || clamped.has(row.key)}
							<li class="activity-row tone-{text.tone}">
								<time class="activity-time" datetime={row.event.timestamp}>{formatActivityClock(row.event.timestamp)}</time>
								<span class="activity-glyph" aria-hidden="true">{text.glyph}</span>
								<!-- Text cut at two lines opens in full on click or Enter; it is
								     in the tab order only when there is more to show. -->
								<button
									type="button"
									class="activity-text-toggle"
									tabindex={expandable ? 0 : -1}
									aria-expanded={expandable ? isOpen : undefined}
									title={text.title || undefined}
									onclick={() => toggleRow(row.key)}
								>
									<span class="activity-text" class:open={isOpen} use:watchClamp={row.key}>
										<span class="activity-label">{text.label}</span>{#if text.detail}{' '}<span class="activity-detail" class:muted={text.detailMuted}>{text.detail}</span>{/if}
									</span>
								</button>
								{#if text.meta.length > 0}
									<span class="activity-meta">{text.meta.join(' · ')}</span>
								{/if}
							</li>
						{/if}
					{/each}
				</ol>
			</div>
		{/if}
	</div>
{/if}

<style>
	.activity-side-panel {
		/* No spacing token is this tall: the list's own height before it scrolls. */
		--activity-list-max-height: 280px;
		background: var(--bg-card);
		border: 0;
		border-top: 1px solid var(--border-default);
		display: flex;
		flex-direction: column;
		flex-shrink: 0;
	}

	.panel-header {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		width: 100%;
		background: none;
		border: none;
		border-bottom: 1px solid var(--border-muted);
		padding: var(--space-sm) var(--space-lg);
		cursor: pointer;
		text-align: left;
		transition: background var(--transition-fast);
	}

	.panel-header:hover {
		background: color-mix(in srgb, var(--text-muted) 6%, transparent);
	}

	.activity-side-panel.collapsed .panel-header {
		border-bottom: none;
	}

	.panel-chevron {
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		transition: transform 0.2s ease;
		display: inline-block;
		flex-shrink: 0;
	}

	.panel-chevron.rotated {
		transform: rotate(-90deg);
	}

	.panel-title {
		font-family: var(--font-pixel);
		font-size: 12px;
		text-transform: uppercase;
		letter-spacing: 0.1em;
		color: var(--text-muted);
		flex: 1;
	}

	.panel-count {
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		opacity: 0.5;
	}

	.activity-summary {
		padding: var(--space-sm) var(--space-lg);
		font-family: var(--font-mono);
		font-size: 11px;
		line-height: 1.4;
		color: var(--text-secondary);
		word-break: break-word;
	}

	.activity-scroll {
		max-height: var(--activity-list-max-height);
		overflow-y: auto;
		border-top: 1px solid var(--border-muted);
	}

	.activity-list {
		list-style: none;
		margin: 0;
		padding: 0 0 var(--space-sm);
		display: flex;
		flex-direction: column;
		gap: 2px;
	}

	.activity-turn {
		display: flex;
		align-items: baseline;
		gap: var(--space-sm);
		padding: var(--space-sm) var(--space-lg) 2px;
	}

	.activity-turn-name {
		font-family: var(--font-pixel);
		font-size: 11px;
		text-transform: uppercase;
		letter-spacing: 0.1em;
		color: var(--text-muted);
	}

	.activity-row {
		display: flex;
		align-items: flex-start;
		/* A long trailing fact moves under the text instead of squeezing it. */
		flex-wrap: wrap;
		gap: 0 var(--space-sm);
		padding: 2px var(--space-lg);
		font-family: var(--font-mono);
		font-size: 13px;
		line-height: 1.4;
		color: var(--text-secondary);
	}

	.activity-time {
		flex-shrink: 0;
		font-family: var(--font-mono);
		font-size: 11px;
		line-height: 18px;
		color: var(--text-muted);
		font-variant-numeric: tabular-nums;
	}

	.activity-glyph {
		flex-shrink: 0;
		width: 14px;
		text-align: center;
		color: var(--text-muted);
	}

	.activity-text-toggle {
		flex: 1;
		min-width: 50%;
		display: block;
		padding: 0;
		margin: 0;
		background: none;
		border: none;
		font: inherit;
		color: inherit;
		text-align: left;
		cursor: default;
	}

	.activity-text-toggle[aria-expanded] {
		cursor: pointer;
	}

	.activity-text {
		overflow-wrap: anywhere;
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		overflow: hidden;
	}

	.activity-text.open {
		display: block;
		-webkit-line-clamp: none;
		line-clamp: none;
		overflow: visible;
	}

	.activity-label,
	.activity-detail.muted {
		color: var(--text-muted);
	}

	.activity-meta {
		flex-shrink: 0;
		margin-left: auto;
		font-size: 11px;
		line-height: 18px;
		color: var(--text-muted);
		white-space: nowrap;
	}

	.tone-muted .activity-detail,
	.tone-muted .activity-text {
		color: var(--text-muted);
	}

	.tone-error .activity-glyph,
	.tone-error .activity-meta {
		color: var(--accent-red);
	}

	.activity-more-row {
		padding: var(--space-sm) var(--space-lg) 0;
	}

	.activity-more {
		width: 100%;
		padding: var(--space-xs) var(--space-sm);
		background: none;
		border: 1px solid var(--border-default);
		border-radius: var(--radius-sm);
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-secondary);
		cursor: pointer;
		transition: background var(--transition-fast);
	}

	.activity-more:hover {
		background: color-mix(in srgb, var(--text-muted) 6%, transparent);
	}
</style>
