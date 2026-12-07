<script lang="ts">
	// REVIEW tab: the sessions to review (left) and the review card of the
	// selected one (right). The card's flags are rules over the session's
	// records (`c9watch review`), never a model's judgement. "Open timeline"
	// and each flag's "show" swap the card for the session's timeline, with
	// the flag's moment selected.
	import { onMount } from 'svelte';
	import type { ReviewFlag, SessionActivity, SessionReview } from '$lib/types';
	import { getSessionActivity, openSession } from '$lib/api';
	import { reviewQueue, reviewLoading, reviewError, refreshReviewQueue, setReviewed, REVIEW_WINDOW_HOURS } from '$lib/stores/review';
	import { sessions } from '$lib/stores/sessions';
	import { canSessionAction, sessionKeyOf } from '$lib/provider';
	import { inspectTimelineEvent, timelineFromActivity, type InspectorTabId, type TimelineEvent } from '$lib/timeline';
	import ProviderBadge from './ProviderBadge.svelte';
	import SessionTimelineList from './SessionTimelineList.svelte';
	import TimelineEventInspector from './TimelineEventInspector.svelte';

	/** Rows a card section shows before "more". */
	const SECTION_ROWS = 5;

	let selectedKey = $state<string | null>(null);
	let filesOpen = $state(false);
	let commandsOpen = $state(false);
	let copied = $state(false);
	let marking = $state(false);
	let actionError = $state<string | null>(null);

	// Timeline view of the selected session.
	let timelineOpen = $state(false);
	let activity = $state.raw<SessionActivity | null>(null);
	let activityError = $state<string | null>(null);
	let focusId = $state<string | null>(null);
	let inspected = $state.raw<TimelineEvent | null>(null);
	let inspectorTab = $state<InspectorTabId>('summary');

	onMount(() => {
		void refreshReviewQueue();
	});

	let toReview = $derived($reviewQueue?.toReview ?? []);
	let reviewed = $derived($reviewQueue?.reviewed ?? []);
	let all = $derived([...toReview, ...reviewed]);
	let selected = $derived(all.find((review) => review.sessionKey === selectedKey) ?? toReview[0] ?? reviewed[0] ?? null);
	let liveSession = $derived(selected ? ($sessions.find((s) => sessionKeyOf(s) === selected.sessionKey) ?? null) : null);
	let canJump = $derived(liveSession !== null && canSessionAction(liveSession, 'open'));
	let timelineEvents = $derived(timelineFromActivity(activity).events);
	let inspectorModel = $derived(inspected ? inspectTimelineEvent(inspected) : null);

	function select(review: SessionReview) {
		if (review.sessionKey === selected?.sessionKey) return;
		selectedKey = review.sessionKey;
		filesOpen = false;
		commandsOpen = false;
		actionError = null;
		closeTimeline();
	}

	// ── Text ─────────────────────────────────────────────────────────

	function clock(timestamp: string | undefined): string {
		if (!timestamp) return '';
		const date = new Date(timestamp);
		if (isNaN(date.getTime())) return '';
		return date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
	}

	function homePath(path: string | undefined): string {
		if (!path) return '';
		return path.replace(/^\/(Users|home)\/[^/]+/, '~');
	}

	/** `42m`, `1h 5m`, `40s`: whole units, as the card's facts need. */
	function duration(ms: number | undefined): string {
		if (typeof ms !== 'number' || !isFinite(ms) || ms < 0) return '';
		const seconds = Math.round(ms / 1000);
		if (seconds < 60) return `${seconds}s`;
		const minutes = Math.round(ms / 60_000);
		return minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
	}

	function baseName(path: string): string {
		return path.split('/').pop() || path;
	}

	function flagCount(review: SessionReview): string {
		const n = review.flags.length;
		return n === 0 ? 'no flags' : n === 1 ? '1 flag' : `${n} flags`;
	}

	function endedText(review: SessionReview): string {
		switch (review.endedAs) {
			case 'saidDone': return 'ended: said it was done';
			case 'waitingForYou': return 'ended: waiting for you';
			case 'stoppedByYou': return 'ended: you stopped it';
			default: return 'ended mid-turn';
		}
	}

	function cost(value: number | null | undefined): string {
		return typeof value === 'number' ? `$${value.toFixed(2)}` : '—';
	}

	function lines(added: number | undefined, removed: number | undefined): { added: string; removed: string } | null {
		if (added === undefined && removed === undefined) return null;
		return { added: `+${added ?? 0}`, removed: `−${removed ?? 0}` };
	}

	let orderedCommands = $derived.by(() => {
		if (!selected) return [];
		// Failed first, then the rest; newest first in each.
		const failed = (c: { status?: string }) => (c.status === 'error' ? 0 : 1);
		return [...selected.commands.items].sort((a, b) => failed(a) - failed(b) || b.seq - a.seq);
	});

	let lastRun = $derived(selected ? (selected.facts.lastTest ?? selected.facts.lastCheck ?? null) : null);
	let lastRunLabel = $derived(selected?.facts.lastTest ? 'Last test run' : selected?.facts.lastCheck ? 'Last check' : 'Last test run');

	// ── Actions ──────────────────────────────────────────────────────

	async function toggleReviewed() {
		if (!selected || marking) return;
		marking = true;
		actionError = null;
		const current = selected;
		const nextKey = current.reviewedAt ? current.sessionKey : (toReview.find((r) => r.sessionKey !== current.sessionKey)?.sessionKey ?? current.sessionKey);
		try {
			const updated = await setReviewed(current, !current.reviewedAt);
			if (updated) selectedKey = nextKey;
			else actionError = 'Marking is not available here.';
		} catch (error) {
			actionError = error instanceof Error ? error.message : String(error);
		} finally {
			marking = false;
		}
	}

	async function jump() {
		if (!liveSession) return;
		try {
			await openSession(liveSession);
		} catch (error) {
			actionError = error instanceof Error ? error.message : String(error);
		}
	}

	async function copyCommand() {
		if (!selected) return;
		try {
			await navigator.clipboard.writeText(`c9watch review ${selected.sessionKey}`);
			copied = true;
			setTimeout(() => (copied = false), 1500);
		} catch {
			// The clipboard can be refused; the command stays on the button.
		}
	}

	async function openTimeline(seq: number | null = null) {
		if (!selected) return;
		const review = selected;
		timelineOpen = true;
		focusId = null;
		inspected = null;
		inspectorTab = 'summary';
		if (activity?.sessionKey !== review.sessionKey) {
			activity = null;
			activityError = null;
			try {
				const read = await getSessionActivity(review.sessionId, review.provider);
				if (selected?.sessionKey !== review.sessionKey) return;
				activity = read;
				if (!read) activityError = 'The timeline is not available here.';
			} catch (error) {
				activityError = error instanceof Error ? error.message : String(error);
			}
		}
		focusId = seq === null ? null : `activity-${seq}`;
	}

	function closeTimeline() {
		timelineOpen = false;
		focusId = null;
		inspected = null;
	}

	function showFlag(flag: ReviewFlag) {
		void openTimeline(flag.seq);
	}
</script>

<div class="review">
	<aside class="list" aria-label="Sessions to review">
		<div class="list-head">
			<span>To review · {toReview.length}</span>
			<button type="button" class="refresh" onclick={() => refreshReviewQueue()} disabled={$reviewLoading} title="Read the sessions again">
				{$reviewLoading ? 'reading…' : `last ${REVIEW_WINDOW_HOURS}h ↻`}
			</button>
		</div>
		{#if $reviewError}
			<div class="list-note bad" role="alert">{$reviewError}</div>
		{:else if $reviewQueue === null && !$reviewLoading}
			<div class="list-note">Review is available in the desktop app.</div>
		{:else if $reviewQueue === null}
			<div class="list-note">Reading recent sessions…</div>
		{:else if toReview.length === 0}
			<div class="list-note">Nothing to review. Claude Code and Codex sessions that changed files or ran commands in the last {REVIEW_WINDOW_HOURS} hours show up here.</div>
		{/if}
		{#each toReview as review (review.sessionKey)}
			<button type="button" class="item" class:sel={selected?.sessionKey === review.sessionKey} onclick={() => select(review)}>
				<span class="r1">
					<span class="ti">{review.title ?? review.sessionId}</span>
					<ProviderBadge provider={review.provider} compact />
				</span>
				<span class="r2">
					{#if review.flags.length > 0}
						<span class:fl={review.verdict.level === 'look'} class:bad={review.verdict.level === 'check'}>▲ {flagCount(review)}</span>
					{:else}
						<span class="ok">✓ no flags</span>
					{/if}
					<span>{review.files.count} {review.files.count === 1 ? 'file' : 'files'}</span>
					{#if review.facts.durationMs !== undefined}<span>{duration(review.facts.durationMs)}</span>{/if}
					{#if typeof review.facts.cost === 'number'}<span>{cost(review.facts.cost)}</span>{/if}
				</span>
			</button>
		{/each}
		{#if reviewed.length > 0}
			<div class="list-head reviewed-head"><span>Reviewed · {reviewed.length}</span></div>
			{#each reviewed as review (review.sessionKey)}
				<button type="button" class="item done" class:sel={selected?.sessionKey === review.sessionKey} onclick={() => select(review)}>
					<span class="r1">
						<span class="ti">{review.title ?? review.sessionId}</span>
						<ProviderBadge provider={review.provider} compact />
					</span>
					<span class="r2"><span>✓ reviewed {clock(review.reviewedAt)}</span></span>
				</button>
			{/each}
		{/if}
	</aside>

	{#if selected && timelineOpen}
		<section class="timeline" aria-label="Timeline">
			<header class="timeline-head">
				<button type="button" class="btn" onclick={closeTimeline}>← Review card</button>
				<span class="timeline-title">{selected.title ?? selected.sessionId}</span>
				<ProviderBadge provider={selected.provider} compact />
			</header>
			<div class="timeline-body">
				<div class="timeline-list">
					{#if activityError}
						<div class="list-note bad" role="alert">{activityError}</div>
					{:else if !activity}
						<div class="list-note">Reading the timeline…</div>
					{:else}
						<SessionTimelineList events={timelineEvents} {focusId} onInspect={(event) => (inspected = event)} />
					{/if}
				</div>
				<div class="timeline-inspector">
					<TimelineEventInspector event={inspected} model={inspectorModel} bind:tab={inspectorTab} />
				</div>
			</div>
		</section>
	{:else if selected}
		{@const r = selected}
		<section class="card" aria-label="Review card">
			<h2 class="h1"><span class="title">{r.title ?? r.sessionId}</span> <ProviderBadge provider={r.provider} compact /></h2>
			<div class="meta">
				{#if r.projectPath}<span>{homePath(r.projectPath)}</span>{/if}
				{#if r.gitBranch}<span>branch {r.gitBranch}</span>{/if}
				{#if r.startedAt}<span>{clock(r.startedAt)} – {clock(r.endedAt)}</span>{/if}
				<span>{endedText(r)}</span>
			</div>

			<div class={`verdict ${r.verdict.level}`}>
				<span class="k">{r.verdict.level === 'check' ? 'Check before trusting' : r.verdict.level === 'look' ? 'Worth a look' : 'Nothing flagged'}</span>
				<span class="v">{r.verdict.text}</span>
			</div>

			{#if r.flags.length > 0}
				<div class="sec">
					<div class="sh">Flags <i>each one links to the exact moment in the timeline</i></div>
					{#each r.flags as flag (flag.kind + flag.seq)}
						<div class="flag" class:high={flag.severity === 'high'}>
							<span class="ic" aria-hidden="true">▲</span>
							<div>
								<div class="tt">{flag.title}</div>
								<div class="ev">
									{#if flag.kind === 'claimedSuccess' || flag.kind === 'endedOnFailure'}
										{clock(flag.timestamp)} <b class="bad">{flag.command ?? 'command'}</b> {flag.exitCode !== undefined ? `exited ${flag.exitCode}` : 'failed'}
										{#if flag.editedAfter && flag.editedAfter.length > 0}→ edited {flag.editedAfter.map(baseName).join(', ')}{/if}
										→ no {flag.title.endsWith('test run') ? 'test run' : 'check'} after
										{#if flag.quote}→ <q>{flag.quote}</q>{/if}
									{:else if flag.kind === 'outsideProject'}
										{clock(flag.timestamp)} edited <span class="out">{flag.path}</span>
										{#if flag.added !== undefined}({lines(flag.added, flag.removed)?.added}{flag.removed ? ` ${lines(flag.added, flag.removed)?.removed}` : ''}){/if}
									{:else}
										{clock(flag.timestamp)} <b>{flag.command}</b>
									{/if}
								</div>
							</div>
							<button type="button" class="go" onclick={() => showFlag(flag)}>show ▸</button>
						</div>
					{/each}
				</div>
			{/if}

			<div class="sec cols">
				<div>
					<div class="sh">Changed <i>{r.files.count} {r.files.count === 1 ? 'file' : 'files'}{#if r.files.added !== undefined}{' · '}<span class="add">+{r.files.added}</span> <span class="del">−{r.files.removed ?? 0}</span>{/if}</i></div>
					{#if r.files.items.length === 0}<div class="row empty"><span class="p">No file changed.</span></div>{/if}
					{#each filesOpen ? r.files.items : r.files.items.slice(0, SECTION_ROWS) as file (file.path)}
						{@const n = lines(file.added, file.removed)}
						<div class="row" title={file.path}>
							<span class="p" class:out={file.outsideProject}>{file.displayPath}</span>
							<span>
								{#if file.deleted}<span class="del">deleted</span>
								{:else if file.created && n}<span class="add">{n.added} new</span>
								{:else if n}<span class="add">{n.added}</span> <span class="del">{n.removed}</span>
								{:else}<span class="x">{file.edits} {file.edits === 1 ? 'edit' : 'edits'}</span>{/if}
							</span>
						</div>
					{/each}
					{#if r.files.items.length > SECTION_ROWS}
						<button type="button" class="more" onclick={() => (filesOpen = !filesOpen)}>{filesOpen ? 'less' : `${r.files.items.length - SECTION_ROWS} more`}</button>
					{/if}
				</div>
				<div>
					<div class="sh">Ran <i>{r.commands.count} {r.commands.count === 1 ? 'command' : 'commands'}{#if r.commands.failed > 0}{' · '}<span class="bad">{r.commands.failed} failed</span>{/if}</i></div>
					{#if orderedCommands.length === 0}<div class="row empty"><span class="p">No command run.</span></div>{/if}
					{#each commandsOpen ? orderedCommands : orderedCommands.slice(0, SECTION_ROWS) as command (command.seq)}
						<div class="row" title={command.command}>
							<span class="p" class:bad={command.status === 'error'}>{command.command ?? '(command text not recorded)'}</span>
							<span class="x">{command.status === 'error' ? (command.exitCode !== undefined ? `exit ${command.exitCode}` : 'failed') : command.status === 'ok' ? 'ok' : 'no result'} · {clock(command.timestamp)}</span>
						</div>
					{/each}
					{#if orderedCommands.length > SECTION_ROWS}
						<button type="button" class="more" onclick={() => (commandsOpen = !commandsOpen)}>{commandsOpen ? 'less' : `${orderedCommands.length - SECTION_ROWS} more`}</button>
					{/if}
				</div>
			</div>

			<div class="facts">
				<div><div class="k">Duration</div><div class="v">{duration(r.facts.durationMs) || '—'} {#if r.facts.activeMs > 0}<small>working {duration(r.facts.activeMs)}</small>{/if}</div></div>
				<div><div class="k">Waited on you</div><div class="v">{r.facts.waits}× {#if r.facts.waitMs > 0}<small>{duration(r.facts.waitMs)} total</small>{/if}</div></div>
				<div><div class="k">Cost</div><div class="v">{cost(r.facts.cost)}</div></div>
				<div><div class="k">Subagents</div><div class="v">{r.facts.subagents}</div></div>
				<div>
					<div class="k">{lastRunLabel}</div>
					{#if lastRun}
						<div class="v" class:bad={lastRun.status === 'error'} class:ok={lastRun.status === 'ok'}>{lastRun.status === 'error' ? 'failed' : 'passed'} <small>{clock(lastRun.timestamp)}</small></div>
					{:else}
						<div class="v none">none</div>
					{/if}
				</div>
			</div>

			<div class="act">
				<button type="button" class="btn pri" onclick={toggleReviewed} disabled={marking}>{r.reviewedAt ? 'Mark not reviewed' : 'Mark reviewed'}</button>
				<button type="button" class="btn" onclick={() => openTimeline()}>Open timeline</button>
				<button type="button" class="btn" onclick={jump} disabled={!canJump} title={canJump ? 'Bring the session’s terminal or app to the front' : 'The session is not running'}>Jump to session</button>
				<button type="button" class="btn gh" onclick={copyCommand} title="Copy the command that prints this card as JSON">{copied ? 'copied' : `c9watch review ${r.sessionKey.slice(0, r.sessionKey.indexOf(':') + 5)}…`}</button>
			</div>
			{#if actionError}<div class="action-error" role="alert">{actionError}</div>{/if}
		</section>
	{:else}
		<section class="card empty-card"></section>
	{/if}
</div>

<style>
	.review {
		flex: 1;
		min-height: 0;
		display: grid;
		grid-template-columns: 340px 1fr;
		font-size: 13px;
	}
	.list {
		border-right: 1px solid var(--border-muted);
		padding: 14px 0;
		overflow-y: auto;
	}
	.list-head {
		font-family: var(--font-mono);
		font-size: 11px;
		letter-spacing: 0.1em;
		color: var(--text-muted);
		padding: 6px 20px 10px;
		text-transform: uppercase;
		display: flex;
		justify-content: space-between;
		align-items: baseline;
	}
	.reviewed-head { margin-top: 14px; }
	.refresh {
		font: inherit;
		letter-spacing: inherit;
		text-transform: inherit;
		color: var(--text-muted);
		background: none;
		border: 0;
		padding: 0;
		cursor: pointer;
	}
	.refresh:hover:not(:disabled) { color: var(--text-primary); }
	.list-note {
		padding: 10px 20px;
		color: var(--text-secondary);
		line-height: 1.5;
	}
	.item {
		display: block;
		width: 100%;
		text-align: left;
		background: none;
		color: inherit;
		font: inherit;
		padding: 12px 20px;
		border: 0;
		border-left: 2px solid transparent;
		border-bottom: 1px solid var(--border-muted);
		cursor: pointer;
	}
	.item:hover { background: var(--bg-elevated); }
	.item.sel { background: var(--bg-card); border-left-color: var(--text-primary); }
	.item.done { opacity: 0.45; }
	.item.done.sel { opacity: 0.8; }
	.r1 { display: flex; gap: 8px; align-items: center; }
	.ti { font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; flex: 1; }
	.r2 {
		margin-top: 6px;
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		display: flex;
		gap: 10px;
	}
	.fl, .out { color: var(--accent-amber); }
	.ok { color: var(--accent-green); }
	.bad { color: var(--accent-red); }
	.add { color: #5be3a0; }
	.del { color: #ff7a7a; }

	.card {
		padding: 22px 28px;
		overflow-y: auto;
		min-width: 0;
	}
	.h1 {
		display: flex;
		align-items: center;
		gap: 10px;
		font-size: 20px;
		font-weight: 600;
		margin: 0;
	}
	.h1 .title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
	.meta {
		margin-top: 6px;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-secondary);
		display: flex;
		flex-wrap: wrap;
		gap: 4px 14px;
	}
	.verdict {
		margin-top: 16px;
		padding: 12px 14px;
		border: 1px solid var(--border-default);
		display: flex;
		gap: 12px;
		align-items: baseline;
	}
	.verdict.check { border-color: var(--accent-amber); background: rgba(255, 102, 0, 0.06); }
	.verdict.look { border-color: rgba(255, 102, 0, 0.45); }
	.verdict.clear { border-color: rgba(0, 255, 136, 0.35); }
	.verdict .k {
		font-family: var(--font-mono);
		font-size: 11px;
		letter-spacing: 0.1em;
		text-transform: uppercase;
		white-space: nowrap;
		color: var(--accent-amber);
	}
	.verdict.clear .k { color: var(--accent-green); }
	.verdict .v { color: var(--text-primary); }

	.sec { margin-top: 18px; }
	.sh {
		font-family: var(--font-mono);
		font-size: 11px;
		letter-spacing: 0.1em;
		color: var(--text-muted);
		text-transform: uppercase;
		margin-bottom: 8px;
		display: flex;
		gap: 10px;
	}
	.sh i { font-style: normal; color: var(--text-secondary); text-transform: none; letter-spacing: 0.03em; }
	.flag {
		display: grid;
		grid-template-columns: 16px 1fr auto;
		gap: 10px;
		padding: 9px 12px;
		border: 1px solid var(--border-muted);
		border-left: 2px solid var(--accent-amber);
		background: var(--bg-elevated);
		margin-bottom: 6px;
		align-items: baseline;
	}
	.flag.high { border-left-color: var(--accent-red); }
	.flag .ic { color: var(--accent-amber); }
	.flag.high .ic { color: var(--accent-red); }
	.flag .tt { font-weight: 500; }
	.flag .ev {
		margin-top: 3px;
		font-family: var(--font-mono);
		font-size: 11.5px;
		color: var(--text-secondary);
		line-height: 1.5;
		overflow-wrap: anywhere;
	}
	.flag .ev q { color: var(--text-description); }
	.flag .ev b { font-weight: 600; }
	.go {
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		white-space: nowrap;
		background: none;
		border: 0;
		padding: 0;
		cursor: pointer;
	}
	.go:hover { color: var(--text-primary); }

	.cols { display: grid; grid-template-columns: 1fr 1fr; gap: 28px; }
	.row {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		gap: 10px;
		font-family: var(--font-mono);
		font-size: 12px;
		padding: 4px 0;
		color: var(--text-description);
	}
	.row .p { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.row.empty .p { color: var(--text-muted); }
	.row .x { color: var(--text-muted); white-space: nowrap; }
	.more {
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		background: none;
		border: 0;
		padding: 4px 0;
		cursor: pointer;
	}
	.more:hover { color: var(--text-primary); }

	.facts {
		display: grid;
		grid-template-columns: repeat(5, minmax(0, 1fr));
		border: 1px solid var(--border-muted);
		margin-top: 18px;
	}
	.facts > div { padding: 10px 12px; border-right: 1px solid var(--border-muted); min-width: 0; }
	.facts > div:last-child { border: 0; }
	.facts .k {
		font-family: var(--font-mono);
		font-size: 10px;
		letter-spacing: 0.1em;
		color: var(--text-muted);
		text-transform: uppercase;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.facts .v { margin-top: 4px; font-family: var(--font-mono); font-size: 15px; white-space: nowrap; }
	.facts .v.none { color: var(--text-muted); }
	.facts small { color: var(--text-muted); font-size: 11px; }

	.act { margin-top: 18px; display: flex; gap: 10px; flex-wrap: wrap; }
	.btn {
		font-family: var(--font-mono);
		font-size: 11px;
		letter-spacing: 0.1em;
		text-transform: uppercase;
		border: 1px solid var(--border-default);
		padding: 8px 14px;
		color: var(--text-primary);
		background: none;
		cursor: pointer;
	}
	.btn:hover:not(:disabled) { border-color: var(--text-primary); }
	.btn:disabled { color: var(--text-muted); cursor: default; }
	.btn.pri { background: var(--text-primary); color: #000; border-color: var(--text-primary); }
	.btn.pri:disabled { opacity: 0.6; }
	.btn.gh { color: var(--text-secondary); margin-left: auto; text-transform: none; letter-spacing: 0.03em; }
	.action-error { margin-top: 10px; color: var(--accent-red); font-family: var(--font-mono); font-size: 12px; }

	.timeline { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
	.timeline-head {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 12px 20px;
		border-bottom: 1px solid var(--border-muted);
	}
	.timeline-title { font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.timeline-body { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) 360px; }
	.timeline-list { min-height: 0; overflow: hidden; display: flex; flex-direction: column; }
	.timeline-inspector { border-left: 1px solid var(--border-muted); min-height: 0; overflow-y: auto; }

	@media (max-width: 900px) {
		.review { grid-template-columns: 240px 1fr; }
		.card { padding: 18px 20px; }
		.cols { grid-template-columns: 1fr; gap: 12px; }
		.facts { grid-template-columns: repeat(3, minmax(0, 1fr)); }
		.facts > div { border-bottom: 1px solid var(--border-muted); }
		.timeline-body { grid-template-columns: 1fr; }
		.timeline-inspector { display: none; }
	}
</style>
