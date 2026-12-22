<script lang="ts">
	// Monitor tree view (opt-in: the "Tree" entry of the sort menu). One row
	// per session or Claude Code subagent, children in a nested list under
	// the session that started them, so assistive technology reads the
	// level, the position and the count of each row. The relations come
	// from `buildSessionTree`, the same rules `c9watch tree` prints
	// (src/lib/session-tree.ts).
	import type { MessagePeer, Session } from '$lib/types';
	import { visibleSubagentsBySession, type SubagentInfo } from '$lib/stores/subagents';
	import { buildSessionTree, type SessionTreeNode } from '$lib/session-tree';
	import { getSessionStatusColor, getSessionStatusLabel, getSubagentStatusColor, statusTextColor, getSubagentStatusLabel } from '$lib/status-utils';
	import { sessionDisplayTitle } from '$lib/session-utils';
	import { canSessionAction, sessionKeyOf } from '$lib/provider';
	import ProviderBadge from './ProviderBadge.svelte';
	import { isStatusUncertain, uncertainStatusTitle } from '$lib/harness-utils';
	import { pendingRequest } from '$lib/pending-request';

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
		if (node.type === 'session' && node.inferred) return 'INFERRED';
		return node.relation ? RELATION_LABELS[node.relation] : null;
	}

	// Live sessions by key, to name a message peer by its session.
	let liveByKey = $derived(new Map(sessions.map((s) => [sessionKeyOf(s), s])));

	/** A peer's live session, when the messages name one. */
	function peerSession(peer: MessagePeer): Session | undefined {
		return peer.sessionKey ? liveByKey.get(peer.sessionKey) : undefined;
	}

	/** An agent or session ID rather than a name: shown cut short. */
	function looksLikeId(name: string): boolean {
		return /^(local_|session_)?[0-9a-f][0-9a-f-]{7,}$/i.test(name) || /^(local_|session_)[0-9a-z]{8,}$/i.test(name);
	}

	/**
	 * A peer by its live session's title (a teammate by its name), else the
	 * subagent description the backend found for an agent ID, else the name
	 * the messages carry; an ID with no name is cut to 8 characters.
	 */
	function peerLabel(peer: MessagePeer): string {
		const session = peerSession(peer);
		// A remote view without conversation access gets no names.
		if (!peer.name) return session && !session.teammate ? sessionDisplayTitle(session) || 'peer' : 'peer';
		if (session && !session.teammate) return sessionDisplayTitle(session) || peer.name;
		if (session) return peer.name;
		if (peer.label) return peer.label;
		if (looksLikeId(peer.name)) return `${peer.name.replace(/^(local_|session_)/, '').slice(0, 8)}…`;
		return peer.name;
	}

	function endedTitle(node: Extract<Node, { type: 'ended' }>): string {
		const started = new Date(node.ended.startedAt).toLocaleString();
		const ended = new Date(node.ended.endedAt).toLocaleString();
		return `Started by this session's command (derived-from record) · ${started} – ${ended}`;
	}

	function projectName(path: string): string {
		return path.replace(/\/+$/, '').split('/').pop() || path;
	}

	/** The message peers of a session row, or none. */
	function peersOf(node: Node): MessagePeer[] {
		return node.type === 'session' ? (node.session.messagePeers ?? []) : [];
	}

	function peerTitle(peer: MessagePeer): string {
		const parts = [];
		if (peer.sent) parts.push(`sent ${peer.sent}`);
		if (peer.received) parts.push(`received ${peer.received}`);
		const where = peerSession(peer) ? '' : peer.label ? ' · subagent, no live session' : ' · name only, no live session found';
		return `${peer.name || 'peer'}: ${parts.join(', ')}${where}`;
	}
</script>

{#snippet branch(nodes: Node[], depth: number, msgsAfter = false)}
	{#each nodes as node, i (node.key)}
		{@const relation = relationLabel(node)}
		{@const peers = peersOf(node)}
		{@const inferred = node.type === 'session' && !!node.inferred}
		<li class="tree-item" class:child={depth > 0} class:last={i === nodes.length - 1 && !msgsAfter} class:inferred style="--depth: {depth}">
			<div class="tree-row" class:child={depth > 0} class:inferred style="--depth: {depth}">
				{#if depth > 0}
					<span class="tree-connector" aria-hidden="true"></span>
				{/if}
				{#if relation}<span class="tree-relation" class:inferred title={inferred ? 'Matched by command, folder and start time: the records do not say' : undefined}>{relation}</span>{/if}
				{#if node.type === 'session'}
					{@const session = node.session}
					{@const expandable = canSessionAction(session, 'conversation')}
					{@const uncertain = isStatusUncertain(session)}
					{@const statusColor = uncertain ? 'var(--text-muted)' : getSessionStatusColor(session.status)}
					<span class="tree-dot" style="background: {statusColor}"></span>
					<button
						type="button"
						class="tree-title"
						data-session-key={node.key}
						disabled={!expandable}
						onclick={() => onexpand?.(session)}
					>{sessionDisplayTitle(session) || session.sessionName}</button>
					<span class="col col-prov"><ProviderBadge provider={session.provider} surface={session.surface} compact /></span>
					<span class="tree-project col-proj">{session.sessionName}</span>
					<span class="tree-status col-stat" style="color: {statusTextColor(statusColor)}" title={uncertain ? uncertainStatusTitle(session) : pendingRequest(session)?.line || undefined}>
						{uncertain ? 'Unknown' : getSessionStatusLabel(session.status, session.pendingToolName)}
					</span>
				{:else if node.type === 'ended'}
					<span class="tree-dot ended"></span>
					<span class="tree-title ended" title={endedTitle(node)}>{node.ended.title || node.ended.id}</span>
					<span class="col col-prov"><ProviderBadge provider="claudeCode" compact /></span>
					<span class="tree-project col-proj">{projectName(node.ended.projectPath)}</span>
					<span class="tree-status col-stat ended">Ended</span>
				{:else}
					{@const subagent = node.subagent}
					<span class="tree-dot" style="background: {getSubagentStatusColor(subagent.status)}"></span>
					<span class="tree-title subagent">{subagent.description || subagent.agentType}</span>
					<span class="col col-prov"></span>
					<span class="tree-project col-proj">{subagent.agentType}</span>
					<span class="tree-status col-stat" style="color: {statusTextColor(getSubagentStatusColor(subagent.status))}">
						{getSubagentStatusLabel(subagent.status)}
					</span>
				{/if}
			</div>
			{#if node.children.length > 0 || peers.length > 0}
				<ul class="tree-children">
					{@render branch(node.children, depth + 1, peers.length > 0)}
					{#if peers.length > 0}
						<li class="tree-item child last messages" style="--depth: {depth + 1}">
							<div class="tree-row child messages" style="--depth: {depth + 1}">
								<span class="tree-connector" aria-hidden="true"></span>
								<span class="tree-relation">MSGS</span>
								<span class="tree-peers">
									{#each peers as peer, p (p)}
										{#if p > 0}<span class="peer-sep">·</span>{/if}<span class="peer" class:name-only={!peerSession(peer)} title={peerTitle(peer)}>{peerLabel(peer)}</span> {peer.sent + peer.received}
									{/each}
								</span>
							</div>
						</li>
					{/if}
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

	/*
	 * Branch lines, drawn so they join across the gaps between rows. Each
	 * child item draws the trunk from the gap above it to the middle of its
	 * row (::before) and, unless it is the last child, on to its next
	 * sibling (::after), past its own children. The connector draws the
	 * branch into the row. An inferred link is dashed.
	 */
	.tree-item {
		position: relative;
	}

	.tree-item.child {
		--trunk-x: calc(var(--space-sm) + var(--depth) * 22px - 15px);
		--row-mid: 15px;
	}

	.tree-item.child::before,
	.tree-item.child:not(.last)::after {
		content: '';
		position: absolute;
		left: var(--trunk-x);
		border-left: 1px solid var(--text-muted);
		pointer-events: none;
	}

	.tree-item.child::before {
		top: -4px;
		height: calc(var(--row-mid) + 4px);
	}

	.tree-item.child:not(.last)::after {
		top: var(--row-mid);
		bottom: -2px;
	}

	.tree-item.child.inferred::before {
		border-left-style: dashed;
	}

	.tree-connector {
		position: relative;
		align-self: stretch;
		margin-left: -15px;
		width: 11px;
		flex-shrink: 0;
	}

	.tree-connector::after {
		content: '';
		position: absolute;
		left: 0;
		right: 0;
		top: 50%;
		border-top: 1px solid var(--text-muted);
	}

	.tree-row.inferred .tree-connector::after {
		border-top-style: dashed;
	}

	.tree-row.inferred .tree-title {
		color: var(--text-secondary);
	}

	.tree-relation.inferred {
		border-style: dashed;
	}

	.tree-peers {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--text-muted);
	}

	.peer {
		color: var(--text-secondary);
	}

	.peer-sep {
		margin: 0 1ch;
	}

	.peer.name-only {
		font-style: italic;
		color: var(--text-muted);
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
	.tree-title.subagent,
	.tree-title.ended {
		cursor: default;
		color: var(--text-secondary);
	}

	/* A session that ran and is gone: hollow dot, muted status. */
	.tree-dot.ended {
		background: transparent;
		border: 1px solid var(--text-muted);
	}

	.tree-status.ended {
		color: var(--text-muted);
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
