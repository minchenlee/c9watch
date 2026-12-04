<script lang="ts">
	// Monitor tree view (opt-in: the "Tree" entry of the sort menu). One row
	// per session or Claude Code subagent, children indented under the
	// session that started them. The relations come from `buildSessionTree`,
	// the same rules `c9watch tree` prints (src/lib/session-tree.ts).
	import type { Session } from '$lib/types';
	import { visibleSubagentsBySession, type SubagentInfo } from '$lib/stores/subagents';
	import { buildSessionTree, flattenSessionTree, type SessionTreeRow } from '$lib/session-tree';
	import { getSessionStatusColor, getSessionStatusLabel, getSubagentStatusColor, getSubagentStatusLabel } from '$lib/status-utils';
	import { sessionDisplayTitle } from '$lib/session-utils';
	import { canSessionAction, sessionKeyOf } from '$lib/provider';
	import ProviderBadge from './ProviderBadge.svelte';

	interface Props {
		/** Live sessions, in the order roots are listed. */
		sessions: Session[];
		onexpand?: (session: Session) => void;
	}

	let { sessions, onexpand }: Props = $props();

	// Subscribing here, not in the page, keeps the subagent scan running
	// only while the tree view is shown.

	// Roots follow the order of `sessions`; children keep the tree's order.
	let rows = $derived.by(() => {
		const order = new Map(sessions.map((s, i) => [sessionKeyOf(s), i]));
		const roots = buildSessionTree(sessions, $visibleSubagentsBySession).sort(
			(a, b) => (order.get(a.key) ?? 0) - (order.get(b.key) ?? 0)
		);
		return flattenSessionTree(roots);
	});

	const RELATION_LABELS = { subagent: 'SUBAGENT', teammate: 'MATE', thread: 'THREAD' } as const;

	function relationLabel(row: SessionTreeRow<Session, SubagentInfo>): string | null {
		return row.node.relation ? RELATION_LABELS[row.node.relation] : null;
	}
</script>

<ul class="session-tree" aria-label="Session tree">
	{#each rows as row (row.node.key)}
		{@const relation = relationLabel(row)}
		<li class="tree-row" class:child={row.depth > 0} style="--depth: {row.depth}">
			{#if row.depth > 0}
				<span class="tree-connector" aria-hidden="true">{row.last ? '└─' : '├─'}</span>
			{/if}
			{#if row.node.type === 'session'}
				{@const session = row.node.session}
				{@const expandable = canSessionAction(session, 'conversation')}
				<span class="tree-dot" style="background: {getSessionStatusColor(session.status)}"></span>
				<button
					type="button"
					class="tree-title"
					disabled={!expandable}
					onclick={() => onexpand?.(session)}
				>{sessionDisplayTitle(session) || session.sessionName}</button>
				{#if relation}<span class="tree-relation">{relation}</span>{/if}
				<ProviderBadge provider={session.provider} surface={session.surface} compact />
				<span class="tree-project">{session.sessionName}</span>
				<span class="tree-status" style="color: {getSessionStatusColor(session.status)}">
					{getSessionStatusLabel(session.status, session.pendingToolName)}
				</span>
			{:else}
				{@const subagent = row.node.subagent}
				<span class="tree-dot" style="background: {getSubagentStatusColor(subagent.status)}"></span>
				<span class="tree-title subagent">{subagent.description || subagent.agentType}</span>
				{#if relation}<span class="tree-relation">{relation}</span>{/if}
				<span class="tree-project">{subagent.agentType}</span>
				<span class="tree-status" style="color: {getSubagentStatusColor(subagent.status)}">
					{getSubagentStatusLabel(subagent.status)}
				</span>
			{/if}
		</li>
	{/each}
</ul>

<style>
	.session-tree {
		list-style: none;
		margin: 0;
		padding: var(--space-sm) 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
		font-family: var(--font-mono);
		font-size: 12px;
	}

	.tree-row {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		min-height: 30px;
		padding: 0 var(--space-sm);
		padding-left: calc(var(--space-sm) + var(--depth) * 22px);
		border: 1px solid transparent;
		background: rgba(255, 255, 255, 0.02);
	}

	.tree-row:not(.child) {
		margin-top: var(--space-sm);
		border-color: var(--border-default);
	}

	.tree-row:first-child {
		margin-top: 0;
	}

	.tree-connector {
		color: var(--text-muted);
		margin-left: -18px;
		width: 14px;
		flex-shrink: 0;
	}

	.tree-dot {
		width: 8px;
		height: 8px;
		flex-shrink: 0;
	}

	.tree-title {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		padding: 0;
		border: 0;
		background: none;
		color: var(--text-primary);
		font: inherit;
		text-align: left;
		cursor: pointer;
	}

	.tree-title:disabled,
	.tree-title.subagent {
		cursor: default;
		color: var(--text-secondary);
	}

	.tree-title:not(:disabled):hover,
	.tree-title:not(:disabled):focus-visible {
		text-decoration: underline;
		outline: none;
	}

	.tree-relation {
		flex-shrink: 0;
		padding: 0 6px;
		border: 1px solid var(--border-default);
		color: var(--text-muted);
		font-size: 8px;
		font-weight: 700;
		letter-spacing: 0.08em;
		line-height: 16px;
	}

	.tree-project {
		flex-shrink: 0;
		max-width: 22%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--text-muted);
	}

	.tree-status {
		flex-shrink: 0;
		min-width: 9.5em;
		text-align: right;
		font-size: 11px;
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}
</style>
