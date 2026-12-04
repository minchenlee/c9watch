<script lang="ts">
	import { flyInX } from '$lib/transitions';
	import type { SessionActivity } from '$lib/types';
	import { activitySummaryLabel, hasActivity, waitingSinceLabel } from '$lib/activity-utils';

	interface Props {
		/** The session's activity, or `null` (none, not read, or another session's). */
		activity: SessionActivity | null;
		/** Owned by the card (it sets the refresh pace), like the Todos panel's. */
		collapsed?: boolean;
		onToggle?: () => void;
		/** Cascade index for the entry transition (parent owns the order). */
		transitionIndex?: number;
	}

	let { activity, collapsed = false, onToggle, transitionIndex = 0 }: Props = $props();

	let shown = $derived(hasActivity(activity));
	let summary = $derived(activitySummaryLabel(activity?.summary));
	let waitingSince = $derived(waitingSinceLabel(activity?.summary));
</script>

{#if shown}
	<div class="activity-side-panel" class:collapsed in:flyInX|global={{ index: transitionIndex }}>
		<button
			type="button"
			class="panel-header"
			onclick={onToggle}
			aria-expanded={!collapsed}
		>
			<span class="panel-chevron" class:rotated={collapsed}>▾</span>
			<span class="panel-title">Activity</span>
		</button>
		{#if !collapsed}
			<div class="activity-summary">
				<span>{summary}</span>
				{#if waitingSince}
					<span>{waitingSince}</span>
				{/if}
			</div>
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
</style>
