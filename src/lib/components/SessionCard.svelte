<script lang="ts">
	import type { Session } from '$lib/types';
	import { SessionStatus } from '$lib/types';
	import { sessionCostMap, costMode } from '$lib/stores/cost';
	import { formatCostOrTokens } from '$lib/cost-utils';
	import { isCostAvailable } from '$lib/cost-semantics';
	import SessionModelLabel from './SessionModelLabel.svelte';
	import { projectLabel, worktreeLabel } from '$lib/project-group';
	import WorkingDuration from './WorkingDuration.svelte';
	import { monitorCardPreferences } from '$lib/stores/monitor-card-preferences';
	import ProviderBadge from './ProviderBadge.svelte';
	import ReviewMark from './ReviewMark.svelte';
	import { canSessionAction, sessionReturnKind, sessionKeyOf } from '$lib/provider';
	import { awayActivity } from '$lib/stores/away';
	import { awayActivityLabel, leadOf, sessionDisplayTitle, teammatesOf, waitingForLabel } from '$lib/session-utils';
	import { sessions as allSessions } from '$lib/stores/sessions';
	import { formatTimeSince } from '$lib/time-utils';
	import { getSessionStatusColor, statusTextColor, getSessionStatusLabel } from '$lib/status-utils';
	import { isStatusUncertain, uncertainStatusTitle } from '$lib/harness-utils';
	import { pendingRequest } from '$lib/pending-request';

	interface Props {
		session: Session;
		compact?: boolean;
		onexpand?: () => void;
		onstop?: () => void;
		onopen?: () => void;
		onrename?: () => void;
	}

	let { session, compact = false, onexpand, onstop, onopen, onrename }: Props = $props();

	let needsAttention = $derived(
		session.status === SessionStatus.NeedsAttention ||
			session.status === SessionStatus.WaitingForInput
	);

	let isBackground = $derived(session.kind === 'background');
	// "cli" is the plain-terminal default and the overwhelming common case;
	// only call out entrypoints that mean something was launched differently
	// (headless `-p`, an IDE extension, MCP, a remote/enterprise surface...).
	let entrypointLabel = $derived(
		session.entrypoint && session.entrypoint !== 'cli' ? session.entrypoint : null
	);
	// Agent teams: a teammate names its lead; a lead lists its live teammates.
	let teammates = $derived(teammatesOf(session, $allSessions));
	let teamLead = $derived(session.teammate ? leadOf(session, $allSessions) : undefined);
	let teamBadge = $derived.by(() => {
		const link = session.teammate;
		if (link) {
			const lead = teamLead ? teamLead.sessionName : link.leadSessionId.slice(0, 8);
			return { label: 'MATE', title: `Teammate ${link.agentName} of lead ${lead}` };
		}
		if (teammates.length) {
			const names = teammates.map((m) => m.teammate?.agentName).join(', ');
			return { label: `LEAD ${teammates.length}`, title: `Lead of ${teammates.length} teammate${teammates.length === 1 ? '' : 's'}: ${names}` };
		}
		return null;
	});
	let isPermission = $derived(session.status === SessionStatus.NeedsAttention);
	let isWaitingInput = $derived(session.status === SessionStatus.WaitingForInput);
	let isWorking = $derived(session.status === SessionStatus.Working);
	let canExpand = $derived(canSessionAction(session, 'conversation'));
	let canOpen = $derived(canSessionAction(session, 'open'));
	let openTitle = $derived(sessionReturnKind(session) === 'native' ? 'Focus exact terminal'
		: session.openTarget === 'project' ? 'Open project only — select the session terminal manually'
		: 'Activate application — exact session focus unavailable');
	let canStop = $derived(canSessionAction(session, 'stop'));
	let canRename = $derived(canSessionAction(session, 'rename'));
	let sourceHealthMeta = $derived.by(() => {
		switch (session.sourceHealth) {
			case 'fresh': return { label: 'LIVE', title: 'Source observation is current', modifier: 'fresh' };
			case 'stale': return { label: 'STALE', title: 'Source observation may be out of date', modifier: 'stale' };
			case 'partial': return { label: 'PARTIAL', title: 'Source observation is incomplete', modifier: 'partial' };
			case 'unavailable': return { label: 'NO SOURCE', title: 'Source observation is unavailable', modifier: 'unavailable' };
			case 'unknown': return { label: 'UNKNOWN', title: 'Source health is unknown', modifier: 'unknown' };
			default: return null;
		}
	});

	// Away summary: only for sessions that wait on the user.
	let waitingLabel = $derived(waitingForLabel(session.waitingFor));
	// What it asks or wants to run: the line that decides whether to go there.
	let request = $derived(pendingRequest(session));
	let away = $derived(session.waitingFor ? $awayActivity[sessionKeyOf(session)] : undefined);
	let awayTitle = $derived(
		away
			? `Since ${new Date(away.sinceMs).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}${away.partial ? ' (older activity not counted)' : ''}`
			: 'No activity data for this provider'
	);

	let tooltipText = $state('');
	let tooltipX = $state(0);
	let tooltipY = $state(0);

	function tipEnter(text: string) { tooltipText = text; }
	function tipLeave() { tooltipText = ''; }
	function tipMove(e: MouseEvent) { tooltipX = e.clientX + 12; tooltipY = e.clientY + 12; }

	// A reported session has no prompt or title: its `<source>/<session>` id names it.
	let cardTitle = $derived(sessionDisplayTitle(session) || (session.provider === 'reported' ? session.id : ''));
	let startedAtIso = $derived(
		session.startedAtMs != null
			? new Date(session.startedAtMs).toISOString()
			: session.modified
	);
	let costRecord = $derived($sessionCostMap.get(sessionKeyOf(session)));
	let costLabel = $derived(
		costRecord ? formatCostOrTokens(costRecord.cost, costRecord.totalTokens, $costMode, isCostAvailable(costRecord)) : null
	);

	// A status c9watch cannot tell shows as Unknown, never as a status (roadmap M2).
	let uncertain = $derived(isStatusUncertain(session));
	let statusColor = $derived(uncertain ? 'var(--text-muted)' : statusTextColor(getSessionStatusColor(session.status)));
	let statusLabel = $derived(
		uncertain ? 'Unknown' : waitingLabel || getSessionStatusLabel(session.status, session.pendingToolName)
	);
	let statusTitle = $derived(uncertain ? uncertainStatusTitle(session) : request?.line || undefined);

	let worktree = $derived(worktreeLabel(session.worktree, session.gitBranch));

	function handleCardClick(e: MouseEvent) {
		const target = e.target as HTMLElement;
		if (target.closest('.action-btn')) {
			return;
		}
		if (canExpand) onexpand?.();
	}

	function handleCardKeydown(e: KeyboardEvent) {
		if (e.key === 'Enter' || e.key === ' ') {
			const target = e.target as HTMLElement;
			if (target.classList.contains('session-card')) {
				e.preventDefault();
				if (canExpand) onexpand?.();
			}
		}
	}


	function handleStop(e: MouseEvent) {
		e.stopPropagation();
		onstop?.();
	}

	function handleOpen(e: MouseEvent) {
		e.stopPropagation();
		onopen?.();
	}

	function handleRenameClick(e: MouseEvent) {
		e.stopPropagation();
		onrename?.();
	}

	let idCopied = $state(false);

	async function copySessionId(e: MouseEvent) {
		e.stopPropagation();
		try {
			await navigator.clipboard.writeText(session.id);
			idCopied = true;
			tooltipText = 'Copied!';
			setTimeout(() => { idCopied = false; tooltipText = ''; }, 1500);
		} catch { /* clipboard API may fail in some contexts */ }
	}

</script>

{#snippet badges()}
	<div class="badge-group">
		{#if sourceHealthMeta}
			<span class="source-health-badge {sourceHealthMeta.modifier}" title={sourceHealthMeta.title}>{sourceHealthMeta.label}</span>
		{/if}
		<SessionModelLabel
			model={$monitorCardPreferences.model ? session.model : null}
			reasoningEffort={$monitorCardPreferences.reasoningEffort ? session.reasoningEffort : null}
		/>
		<span class="session-name-badge">{session.repoRoot ? projectLabel(session.repoRoot) : session.sessionName}</span>
		{#if isBackground}
			<span class="kind-badge" aria-label="Background-pinned session" title="Background-pinned session">BG</span>
		{/if}
		{#if teamBadge}
			<span class="team-badge" aria-label={teamBadge.title} title={teamBadge.title}>{teamBadge.label}</span>
		{/if}
		{#if entrypointLabel}
			<span class="entrypoint-badge" aria-label={`Entrypoint: ${entrypointLabel}`} title={`Entrypoint: ${entrypointLabel}`}>{entrypointLabel}</span>
		{/if}
	</div>
{/snippet}

<div
	class="session-card"
	class:compact
	class:attention={needsAttention}
	class:permission={isPermission}
	class:waiting={isWaitingInput}
	class:working={isWorking}
	onclick={handleCardClick}
	onkeydown={handleCardKeydown}
	role="button"
	tabindex="0"
	data-session-key={sessionKeyOf(session)}
>
	<!-- Card Content -->
	<div class="card-body">

		<!-- Header (Summary as Title) -->
		<div class="card-header">
			<!-- svelte-ignore a11y_no_static_element_interactions -->
			<h3
				class="card-main-title"
				onmouseenter={() => tipEnter(session.id)}
				onmouseleave={tipLeave}
				onmousemove={tipMove}
			>
				{cardTitle}
			</h3>
			<!-- svelte-ignore a11y_click_events_have_key_events -->
			<!-- svelte-ignore a11y_no_static_element_interactions -->
			<span
				class="copy-id-btn"
				class:copied={idCopied}
				onclick={copySessionId}
				onmouseenter={() => tipEnter('Copy session ID')}
				onmouseleave={tipLeave}
				onmousemove={tipMove}
			>
				{#if idCopied}
					<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polyline points="20 6 9 17 4 12" /></svg>
				{:else}
					<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="9" y="9" width="13" height="13" rx="2" ry="2" /><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" /></svg>
				{/if}
			</span>
			<!-- Harness at the top-right, apart from the status badges below. -->
			<span class="card-provider">
				<ReviewMark sessionKey={sessionKeyOf(session)} />
				<ProviderBadge provider={session.provider} surface={session.surface} reportedSource={session.reportedSource} {compact} />
			</span>
		</div>

		{#if tooltipText}
			<div class="id-tooltip" style="left: {tooltipX}px; top: {tooltipY}px;">
				{tooltipText}
			</div>
		{/if}

		<!-- Status first: what the session needs, then its counters -->
		<div class="stats-row">
			<div class="status-label" style="color: {statusColor}" title={statusTitle}>
				<span class="status-mark" aria-hidden="true"></span>
				<span class="status-text">{statusLabel}</span>
			</div>
			{#if $monitorCardPreferences.workingDuration && session.status === SessionStatus.Working}
				<WorkingDuration sessionKey={sessionKeyOf(session)} turnStartedAt={session.turnStartedAtMs} compact />
			{/if}
			{#if compact}
				{@render badges()}
				{#if $monitorCardPreferences.cost && costLabel}
					<span class="cost-pill compact-pill" title={$costMode === 'usd' ? 'Session cost' : 'Session tokens'}>{costLabel}</span>
				{/if}
			{:else}
				<div class="stats-group">
					{#if $monitorCardPreferences.messageCount}
						<span class="message-count">
							<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
								<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
							</svg>
							{session.messageCount}
						</span>
					{/if}
					{#if $monitorCardPreferences.cost && costLabel}
						<span class="cost-pill" title={$costMode === 'usd' ? 'Session cost' : 'Session tokens'}>
							{costLabel}
						</span>
					{/if}
					{#if $monitorCardPreferences.sessionAge}
						<span class="time-badge">{formatTimeSince(startedAtIso)}</span>
					{/if}
				</div>
			{/if}
		</div>

		{#if !compact}
			<!-- Message Preview -->
			{#if request?.line}
				<p class="pending-line" class:question={request.kind === 'question'} title={request.line}>{request.line}</p>
			{:else if session.waitingFor}
				<!-- Away summary: last assistant line + activity since the user last looked -->
				<div class="away-summary">
					<p class="away-line away-message" title={session.lastAssistantMessage ?? ''}>
						{session.lastAssistantMessage || session.latestMessage || session.firstPrompt}
					</p>
					<p class="away-line away-activity" title={awayTitle}>
						<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">
							<circle cx="12" cy="12" r="9" />
							<polyline points="12 7 12 12 15 14" />
						</svg>
						<span>{awayActivityLabel(away)}</span>
					</p>
				</div>
			{:else}
				<p class="task-preview">{session.latestMessage || session.firstPrompt}</p>
			{/if}

			<!-- Where it runs: source health, project, branch -->
			<div class="meta-row">
				{@render badges()}
				<!-- Git Branch -->
				{#if $monitorCardPreferences.gitBranch && (session.gitBranch || worktree)}
					<div class="git-branch">
						<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
							<line x1="6" y1="3" x2="6" y2="15" />
							<circle cx="18" cy="6" r="3" />
							<circle cx="6" cy="18" r="3" />
							<path d="M18 9a9 9 0 0 1-9 9" />
						</svg>
						{#if session.gitBranch}<span class="branch-name">{session.gitBranch}</span>{/if}
						{#if worktree}
							<span class="worktree-name" title={`Worktree ${worktree}: ${session.projectPath}`}>{session.gitBranch ? '· ' : ''}{worktree}</span>
						{/if}
					</div>
				{/if}
			</div>

			<!-- Bottom Actions -->
				<div class="card-actions-container">
					<div class="card-actions">
						{#if canRename}
						<button type="button" class="action-btn" onclick={handleRenameClick} title="Rename">
						<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
							<path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7" />
							<path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z" />
						</svg>
						RENAME
						</button>
						{/if}
						{#if canStop}
						<button type="button" class="action-btn danger" onclick={handleStop} title="Stop">
						<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
							<rect x="6" y="6" width="12" height="12" rx="1" />
						</svg>
						STOP
						</button>
						{/if}
						{#if canOpen}
						<button type="button" class="action-btn primary" onclick={handleOpen} title={openTitle}>
						<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
							<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
							<polyline points="15 3 21 3 21 9" />
							<line x1="10" y1="14" x2="21" y2="3" />
						</svg>
						{session.openTarget === 'project' ? 'PROJECT' : sessionReturnKind(session) === 'native' ? 'FOCUS' : 'APP'}
						</button>
						{/if}
					</div>
				</div>
			{:else}
				<div class="compact-actions">
					{#if canOpen}
					<button type="button" class="action-btn icon-only" onclick={handleOpen} title={openTitle}>
					<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
						<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
						<polyline points="15 3 21 3 21 9" />
						<line x1="10" y1="14" x2="21" y2="3" />
					</svg>
					</button>
					{/if}
				</div>
		{/if}
	</div>


</div>

<style>
	.session-card {
		position: relative;
		display: flex;
		gap: var(--space-lg);
		padding: 14px var(--space-lg) var(--space-md);
		background: var(--bg-card);
		border: 1px solid var(--border-default);
		cursor: pointer;
		/* Hover only. `transition: all` also animates layout when preview text
		   changes on each refresh, and WebKit retains those transitions. */
		transition: border-color 0.2s cubic-bezier(0.16, 1, 0.3, 1), background-color 0.2s cubic-bezier(0.16, 1, 0.3, 1);
		text-align: left;
		width: 100%;
		/* Every card is the same height, and none can clip its buttons. */
		min-height: 214px;
	}


	.session-card:hover {
		border-color: var(--border-strong);
		background: var(--bg-card-hover);
	}

	/* Card Body */
	.card-body {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: var(--space-sm);
	}

	.card-header {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
	}

	.card-main-title {
		flex: 1 1 auto;
		min-width: 0;
	}

	/* Top-right, level with the title's first line. */
	.card-provider {
		display: inline-flex;
		gap: 6px;
		align-self: flex-start;
		flex-shrink: 0;
		margin-left: auto;
		padding-top: 1px;
	}

	.card-main-title {
		font-family: var(--font-sans);
		font-size: 15px;
		font-weight: 600;
		color: var(--text-primary);
		margin: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		line-height: 1.3;
		letter-spacing: -0.005em;
		display: -webkit-box;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		-webkit-box-orient: vertical;
		cursor: default;
	}

	.copy-id-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		flex-shrink: 0;
		width: 20px;
		height: 20px;
		color: var(--text-muted);
		cursor: pointer;
		opacity: 0;
		transition: opacity var(--transition-fast), color var(--transition-fast);
	}

	.card-header:hover .copy-id-btn {
		opacity: 0.6;
	}

	.copy-id-btn:hover {
		opacity: 1 !important;
		color: var(--text-primary);
	}

	.copy-id-btn.copied {
		opacity: 1 !important;
		color: var(--status-input);
	}

	/* Cursor-following tooltip */
	.id-tooltip {
		position: fixed;
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-primary);
		background: var(--bg-elevated);
		border: 1px solid var(--border-default);
		padding: 4px 8px;
		white-space: nowrap;
		pointer-events: none;
		z-index: 9999;
		letter-spacing: 0.02em;
		text-transform: none;
		font-weight: 400;
		box-shadow: 0 4px 12px rgba(0, 0, 0, 0.5);
	}

	.session-name-badge {
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		display: inline-block;
		vertical-align: middle;
		max-width: 100%;
	}

	/* One line, and nothing overlaps: the short badges (provider, LIVE, BG,
	   team) keep their width; the model and the session name give way with
	   an ellipsis. A squeezed badge used to spill its nowrap text over the
	   next one. */
	.badge-group {
		display: inline-flex;
		align-items: center;
		gap: var(--space-sm);
		min-width: 0;
	}

	.badge-group > .source-health-badge,
	.badge-group > .kind-badge,
	.badge-group > .team-badge {
		flex-shrink: 0;
		white-space: nowrap;
	}

	/* Give way in this order: session name, then model, then the timer. */
	.badge-group > .session-name-badge {
		min-width: 3ch;
		flex-shrink: 8;
	}

	.badge-group > :global(.model-label) {
		min-width: 9ch;
		flex-shrink: 4;
	}

	.badge-group > :global(.working-duration) {
		min-width: 4ch;
		flex-shrink: 1;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	/* Single-color health badges: state is carried by the text label, not hue. */
	.source-health-badge {
		font-family: var(--font-pixel);
		font-size: 10px;
		font-weight: 500;
		padding: 1px 5px;
		border: 1px solid var(--border-default);
		text-transform: uppercase;
		letter-spacing: 0.08em;
		display: inline-block;
		vertical-align: middle;
		color: var(--text-secondary);
		background: transparent;
	}

	/* LIVE is the normal state: plain text. The other states keep a box. */
	.source-health-badge.fresh {
		padding: 0;
		border-color: transparent;
		border-width: 0;
		color: var(--text-muted);
	}

	.kind-badge {
		font-family: var(--font-pixel);
		font-size: 10px;
		font-weight: 500;
		color: var(--accent-blue);
		background: color-mix(in srgb, var(--accent-blue) 12%, transparent);
		padding: 1px 5px;
		border: 1px solid color-mix(in srgb, var(--accent-blue) 40%, transparent);
		text-transform: uppercase;
		letter-spacing: 0.1em;
		display: inline-block;
		vertical-align: middle;
	}

	.team-badge {
		font-family: var(--font-pixel);
		font-size: 10px;
		font-weight: 500;
		color: var(--accent-pink);
		background: color-mix(in srgb, var(--accent-pink) 12%, transparent);
		padding: 1px 5px;
		border: 1px solid color-mix(in srgb, var(--accent-pink) 40%, transparent);
		text-transform: uppercase;
		letter-spacing: 0.1em;
		display: inline-block;
		vertical-align: middle;
		white-space: nowrap;
	}

	.entrypoint-badge {
		font-family: var(--font-pixel);
		font-size: 10px;
		font-weight: 500;
		color: var(--accent-purple);
		background: color-mix(in srgb, var(--accent-purple) 12%, transparent);
		padding: 1px 5px;
		border: 1px solid color-mix(in srgb, var(--accent-purple) 40%, transparent);
		text-transform: uppercase;
		letter-spacing: 0.1em;
		display: inline-block;
		vertical-align: middle;
		max-width: 140px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.git-branch {
		display: flex;
		align-items: center;
		gap: 4px;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		min-width: 0;
	}

	.git-branch svg {
		flex-shrink: 0;
	}

	.branch-name {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		min-width: 0;
		max-width: 200px;
	}

	.worktree-name {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		min-width: 0;
		max-width: 140px;
		flex-shrink: 1;
	}

	.time-badge {
		font-family: var(--font-mono);
		font-size: 12px;
		font-weight: 500;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}


	/* Project and branch, the quiet line above the buttons */
	.meta-row {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		min-width: 0;
		margin-top: auto;
	}

	.meta-row > .badge-group {
		flex: 0 1 auto;
	}

	.meta-row > .git-branch {
		flex: 0 1 auto;
	}

	.status-mark {
		flex-shrink: 0;
		width: 6px;
		height: 6px;
		background: currentColor;
	}

	.status-text {
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.stats-row > :global(.working-duration) {
		margin-right: auto;
	}

	/* Status Label */
	.status-label {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		min-width: 0;
		white-space: nowrap;
		font-family: var(--font-mono);
		font-size: 12px;
		font-weight: 500;
		text-transform: uppercase;
		letter-spacing: 0.06em;
	}

	/* Away Summary (replaces the 2-line task preview, so the card does not grow) */
	.away-summary {
		display: flex;
		flex-direction: column;
		gap: 2px;
		min-width: 0;
	}

	.away-line {
		margin: 0;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
	}

	.away-message {
		font-size: 14px;
		line-height: 1.5;
		color: var(--text-body);
	}

	.away-activity {
		display: flex;
		align-items: center;
		gap: 4px;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
	}

	.away-activity svg {
		flex-shrink: 0;
	}

	.away-activity span {
		overflow: hidden;
		text-overflow: ellipsis;
	}

	/* The command, file or question the session is stopped on */
	.pending-line {
		display: -webkit-box;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		-webkit-box-orient: vertical;
		overflow: hidden;
		margin: var(--space-xs) 0;
		font-family: var(--font-mono);
		font-size: 13px;
		line-height: 1.5;
		color: var(--text-primary);
		overflow-wrap: anywhere;
	}

	.pending-line.question {
		font-family: inherit;
		font-size: 14px;
	}

	/* Task Preview */
	.task-preview {
		font-size: 14px;
		color: var(--text-body);
		line-height: 1.5;
		display: -webkit-box;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		-webkit-box-orient: vertical;
		overflow: hidden;
	}

	.message-count {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.cost-pill {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
		white-space: nowrap;
	}

	.cost-pill.compact-pill {
		font-size: 10px;
	}

	/* Card Actions */
	.stats-row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-md);
	}

	.stats-group {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		flex-shrink: 0;
	}

	.card-actions-container {
		display: flex;
		justify-content: flex-end;
		padding-top: 10px;
		border-top: 1px solid var(--border-muted);
	}

	.card-actions {
		display: flex;
		gap: var(--space-xs);
	}

	.action-btn {
		display: flex;
		align-items: center;
		gap: 6px;
		height: 26px;
		padding: 0 9px;
		background: transparent;
		border: 1px solid transparent;
		color: var(--text-muted);
		font-family: var(--font-mono);
		font-size: 10px;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.08em;
		transition: background-color var(--transition-fast), color var(--transition-fast), border-color var(--transition-fast);
		cursor: pointer;
	}

	.action-btn:hover {
		background: var(--bg-card-hover);
		color: var(--text-primary);
		border-color: var(--text-muted);
	}

	.action-btn.danger:hover {
		color: var(--status-permission);
		border-color: var(--status-permission);
	}

	.action-btn.primary {
		background: var(--text-primary);
		color: var(--bg-base);
		border-color: var(--text-primary);
	}

	.action-btn.primary:hover {
		background: var(--text-secondary);
		border-color: var(--text-secondary);
	}

	.action-btn svg {
		flex-shrink: 0;
	}

	/* Compact Mode Styles */
	.session-card.compact {
		height: auto;
		min-height: auto;
		padding: var(--space-md);
		gap: var(--space-md);
		align-items: center;
	}

	.session-card.compact .session-name-badge {
		max-width: 150px;
	}

	.session-card.compact .stats-row > :global(.working-duration) {
		margin-right: 0;
	}

	.session-card.compact .card-body {
		gap: 4px;
		justify-content: center;
		padding-right: 36px;
	}

	.session-card.compact .card-main-title {
		font-size: 13px;
		-webkit-line-clamp: 1;
		line-clamp: 1;
		margin-bottom: 2px;
	}

	.session-card.compact .status-label {
		flex-shrink: 0;
		font-size: 11px;
	}

	.session-card.compact .stats-row {
		justify-content: flex-start;
		gap: var(--space-md);
	}

	.compact-actions {
		position: absolute;
		right: var(--space-md);
		top: 50%;
		transform: translateY(-50%);
	}

	.compact-actions .action-btn {
		background: transparent;
		border-color: transparent;
	}

	.compact-actions .action-btn:hover {
		background: var(--bg-elevated);
		border-color: var(--border-default);
		color: var(--text-primary);
	}

	.action-btn.icon-only {
		padding: 0;
		width: 28px;
		height: 28px;
		justify-content: center;
	}

	/* ── Mobile Responsive ─────────────────────────────────────── */
	@media (max-width: 768px) {
		.session-card {
			height: auto;
			min-height: auto;
			padding: var(--space-md);
		}

		.card-main-title {
			font-size: 13px;
		}

		.stats-row {
			flex-wrap: wrap;
			gap: var(--space-xs);
		}

		.branch-name {
			max-width: 150px;
		}

		.task-preview {
			font-size: 13px;
			-webkit-line-clamp: 2;
			line-clamp: 2;
		}

		.card-actions {
			flex-wrap: wrap;
		}
	}

</style>
