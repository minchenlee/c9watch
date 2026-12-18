<script lang="ts">
	// Monitor tree view (opt-in: the "Tree" entry of the sort menu). One row
	// per session or Claude Code subagent, children in a nested list under
	// the session that started them, so assistive technology reads the
	// level, the position and the count of each row. The relations come
	// from `buildSessionTree`, the same rules `c9watch tree` prints
	// (src/lib/session-tree.ts).
	import type { Session } from '$lib/types';
	import { visibleSubagentsBySession, type SubagentInfo } from '$lib/stores/subagents';
	import { buildSessionTree, type SessionTreeNode } from '$lib/session-tree';
	import { getSessionStatusColor, getSessionStatusLabel, getSubagentStatusColor, getSubagentStatusLabel } from '$lib/status-utils';
	import { sessionDisplayTitle } from '$lib/session-utils';
	import { canSessionAction, sessionKeyOf } from '$lib/provider';
	import ProviderBadge from './ProviderBadge.svelte';
	import { isStatusUncertain, uncertainStatusTitle } from '$lib/harness-utils';

	interface Props {
		/** Live sessions, in the order roots are listed. */
		sessions: Session[];
		onexpand?: (session: Session) => void;
	}

	let { sessions, onexpand }: Props = $props();

	type Node = SessionTreeNode<Session, SubagentInfo>;

	// Subscribing here, not in the page, keeps the subagent scan running
	// only while the tree view is shown.

	// Roots follow the order of `sessions`; children keep the tree's order.
	let roots = $derived.by(() => {
		const order = new Map(sessions.map((s, i) => [sessionKeyOf(s), i]));
		return buildSessionTree(sessions, $visibleSubagentsBySession).sort(
			(a, b) => (order.get(a.key) ?? 0) - (order.get(b.key) ?? 0)
		);
	});

	const RELATION_LABELS = { subagent: 'SUBAGENT', teammate: 'MATE', thread: 'THREAD', launched: 'LAUNCHED' } as const;

	function relationLabel(node: Node): string | null {
		return node.relation ? RELATION_LABELS[node.relation] : null;
	}
</script>

{#snippet branch(nodes: Node[], depth: number)}
	{#each nodes as node, i (node.key)}
		{@const relation = relationLabel(node)}
		<li class="tree-item">
			<div class="tree-row" class:child={depth > 0} style="--depth: {depth}">
				{#if depth > 0}
					<span class="tree-connector" aria-hidden="true">{i === nodes.length - 1 ? '└─' : '├─'}</span>
				{/if}
				{#if relation}<span class="tree-relation">{relation}</span>{/if}
				{#if node.type === 'session'}
					{@const session = node.session}
					{@const expandable = canSessionAction(session, 'conversation')}
					{@const uncertain = isStatusUncertain(session)}
					{@const statusColor = uncertain ? 'var(--text-muted)' : getSessionStatusColor(session.status)}
					<span class="tree-dot" style="background: {statusColor}"></span>
					<button
						type="button"
						class="tree-title"
						disabled={!expandable}
						onclick={() => onexpand?.(session)}
					>{sessionDisplayTitle(session) || session.sessionName}</button>
					<span class="col col-prov"><ProviderBadge provider={session.provider} surface={session.surface} compact /></span>
					<span class="tree-project col-proj">{session.sessionName}</span>
					<span class="tree-status col-stat" style="color: {statusColor}" title={uncertain ? uncertainStatusTitle(session) : undefined}>
						{uncertain ? 'Unknown' : getSessionStatusLabel(session.status, session.pendingToolName)}
					</span>
				{:else}
					{@const subagent = node.subagent}
					<span class="tree-dot" style="background: {getSubagentStatusColor(subagent.status)}"></span>
					<span class="tree-title subagent">{subagent.description || subagent.agentType}</span>
					<span class="col col-prov"></span>
					<span class="tree-project col-proj">{subagent.agentType}</span>
					<span class="tree-status col-stat" style="color: {getSubagentStatusColor(subagent.status)}">
						{getSubagentStatusLabel(subagent.status)}
					</span>
				{/if}
			</div>
			{#if node.children.length > 0}
				<ul class="tree-children">
					{@render branch(node.children, depth + 1)}
				</ul>
			{/if}
		</li>
	{/each}
{/snippet}

<ul class="session-tree" aria-label="Session tree">
	{@render branch(roots, 0)}
</ul>

<style>
	.session-tree,
	.tree-children {
		list-style: none;
		margin: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}

	.session-tree {
		padding: var(--space-sm) 0;
		font-family: var(--font-mono);
		font-size: 12px;
	}

	.tree-children {
		padding: 0;
		margin-top: 2px;
	}

	.session-tree > .tree-item + .tree-item {
		margin-top: var(--space-sm);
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
		border-color: var(--border-default);
	}

	/* The same focus mark as the dense board's rows. */
	.tree-row:has(.tree-title:focus-visible) {
		box-shadow: inset 0 0 0 1px var(--border-focus);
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

	.tree-title:focus-visible {
		/* Shown on the row (above). */
		outline: none;
	}

	.tree-title:disabled,
	.tree-title.subagent {
		cursor: default;
		color: var(--text-secondary);
	}

	.tree-title:not(:disabled):hover {
		text-decoration: underline;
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

	.col { flex-shrink: 0; display: flex; align-items: center; }
	.col-prov { width: 82px; }
	.tree-project.col-proj { width: 16ch; max-width: none; display: block; }
	.tree-status.col-stat { width: 22ch; min-width: 0; text-align: left; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.tree-relation { width: 72px; text-align: center; }
</style>
