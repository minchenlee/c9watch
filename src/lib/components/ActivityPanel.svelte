<script lang="ts">
	import { sessionActivity } from '$lib/stores/activity';
	import { flyInX } from '$lib/transitions';
	import type { Session } from '$lib/types';
	import { sessionKeyOf } from '$lib/provider';
	import {
		activitySummaryLabel,
		describeEvent,
		formatActivityClock,
		hasActivity,
		latestRows,
		openWaitLabel,
		timelineRows
	} from '$lib/activity-utils';

	interface Props {
		session: Session;
		/** Cascade index for the entry transition (parent owns the order). */
		transitionIndex?: number;
	}

	let { session, transitionIndex = 0 }: Props = $props();

	/** Rows shown at first, and added by each "show earlier" press. */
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
	let list = $state<HTMLOListElement>();

	let key = $derived(sessionKeyOf(session));
	// The store holds one session; never show another session's timeline.
	let activity = $derived($sessionActivity?.sessionKey === key ? $sessionActivity.activity : null);
	let shown = $derived(hasActivity(activity));
	let allRows = $derived(timelineRows(activity?.events));
	let page = $derived(latestRows(allRows, limit));
	let summary = $derived(activitySummaryLabel(activity?.summary));
	let waiting = $derived(openWaitLabel(activity?.summary));

	function toggle() {
		collapsed = !collapsed;
		try {
			localStorage.setItem(COLLAPSED_KEY, String(collapsed));
		} catch {
			/* ignore quota / private mode */
		}
	}

	$effect(() => {
		// A different session starts from the latest page again.
		void key;
		limit = PAGE;
	});

	$effect(() => {
		// Opening the list shows the latest events, which are at the end.
		if (list) list.scrollTop = list.scrollHeight;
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
			<span class="panel-count">{activity.events.length}</span>
		</button>
		<div class="activity-summary">
			<span>{summary}</span>
			{#if waiting}
				<span class="activity-waiting">{waiting}</span>
			{/if}
		</div>
		{#if !collapsed}
			<ol class="activity-list" bind:this={list} aria-label="Activity timeline">
				{#if page.hidden > 0}
					<li class="activity-more-row">
						<button type="button" class="activity-more" onclick={() => (limit += PAGE)}>
							Show {Math.min(PAGE, page.hidden)} earlier of {page.hidden}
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
						<li class="activity-row tone-{text.tone}">
							<time class="activity-time" datetime={row.event.timestamp}>{formatActivityClock(row.event.timestamp)}</time>
							<span class="activity-glyph" aria-hidden="true">{text.glyph}</span>
							<span class="activity-text" title={text.title || undefined}>
								<span class="activity-label">{text.label}</span>{#if text.detail}{' '}<span class="activity-detail">{text.detail}</span>{/if}
							</span>
							{#if text.meta.length > 0}
								<span class="activity-meta">{text.meta.join(' · ')}</span>
							{/if}
						</li>
					{/if}
				{/each}
			</ol>
		{/if}
	</div>
{/if}

<style>
	.activity-side-panel {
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
		display: flex;
		flex-direction: column;
		gap: var(--space-xs);
		padding: var(--space-sm) var(--space-lg);
		font-family: var(--font-mono);
		font-size: 11px;
		line-height: 1.4;
		color: var(--text-secondary);
		word-break: break-word;
	}

	.activity-waiting {
		color: var(--status-input);
	}

	.activity-list {
		list-style: none;
		margin: 0;
		padding: 0 0 var(--space-sm);
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-height: 280px;
		overflow-y: auto;
		border-top: 1px solid var(--border-muted);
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

	.activity-text {
		flex: 1;
		min-width: 50%;
		overflow-wrap: anywhere;
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		overflow: hidden;
	}

	.activity-label {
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
