<script lang="ts">
	// REVIEW tab: the sessions to review (left) and the review card of the
	// selected one (right). The card's flags are rules over the session's
	// records (`c9watch review`), never a model's judgement, and no flag is
	// not a pass. "Open timeline", a flag, a file or a command swap the card
	// for the session's timeline at that moment, with the call's change
	// (diff or output) beside it when the conversation holds it.
	import { onMount } from 'svelte';
	import type { Conversation, Message, ReviewChangedFile, ReviewCommand, ReviewFlag, SessionActivity, SessionReview } from '$lib/types';
	import { getConversation, getSessionActivity, openSession, revealInFileManager } from '$lib/api';
	import {
		reviewQueue,
		reviewLoading,
		reviewError,
		refreshReviewQueue,
		reviewRequest,
		setReviewed,
		setManyReviewed,
		REVIEW_WINDOW_HOURS
	} from '$lib/stores/review';
	import { sessions } from '$lib/stores/sessions';
	import { providerFilter } from '$lib/stores/provider-filter';
	import { canSessionAction, matchesProvider, sessionKeyOf } from '$lib/provider';
	import { inspectTimelineEvent, timelineFromActivity, type InspectorTabId, type TimelineEvent } from '$lib/timeline';
	import { parseToolUse, pairToolCalls } from '$lib/tool-calls';
	import ProviderBadge from './ProviderBadge.svelte';
	import SessionTimelineList from './SessionTimelineList.svelte';
	import TimelineEventInspector from './TimelineEventInspector.svelte';
	import ToolCallRow from './ToolCallRow.svelte';

	/** Rows a card section shows before "more". */
	const SECTION_ROWS = 5;

	let selectedKey = $state<string | null>(null);
	let onlyFlagged = $state(false);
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
	/** The flag the timeline was opened for (its index in the card). */
	let flagIndex = $state<number | null>(null);
	/** What else the timeline was opened for: a file or a command. */
	let context = $state<string | null>(null);
	// The conversation, read once per session, for the calls' changes.
	let conversation = $state.raw<Conversation | null>(null);
	let conversationKey = $state<string | null>(null);
	let conversationError = $state<string | null>(null);

	onMount(() => {
		void refreshReviewQueue();
	});

	// A ▲ on Monitor or History asks for one session's card.
	$effect(() => {
		const wanted = $reviewRequest;
		if (!wanted) return;
		selectedKey = wanted;
		filesOpen = false;
		commandsOpen = false;
		actionError = null;
		closeTimeline();
		reviewRequest.set(null);
	});

	let shownProvider = $derived((review: SessionReview) => matchesProvider(review, $providerFilter));
	let allToReview = $derived(($reviewQueue?.toReview ?? []).filter(shownProvider));
	let toReview = $derived(onlyFlagged ? allToReview.filter((review) => review.flags.length > 0) : allToReview);
	let unflagged = $derived(allToReview.filter((review) => review.flags.length === 0));
	let reviewed = $derived(($reviewQueue?.reviewed ?? []).filter(shownProvider));
	let listed = $derived([...toReview, ...reviewed]);
	let selected = $derived(
		[...($reviewQueue?.toReview ?? []), ...($reviewQueue?.reviewed ?? [])].find((review) => review.sessionKey === selectedKey) ??
			toReview[0] ??
			reviewed[0] ??
			null
	);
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

	function ago(timestamp: string | undefined): string {
		if (!timestamp) return '';
		const ms = Date.now() - new Date(timestamp).getTime();
		if (!isFinite(ms)) return '';
		const minutes = Math.max(0, Math.round(ms / 60_000));
		if (minutes < 1) return 'just now';
		if (minutes < 60) return `${minutes}m ago`;
		const hours = Math.round(minutes / 60);
		return hours < 24 ? `${hours}h ago` : `${Math.round(hours / 24)}d ago`;
	}

	function homePath(path: string | undefined): string {
		if (!path) return '';
		return path.replace(/^\/(Users|home)\/[^/]+/, '~');
	}

	function projectName(review: SessionReview): string {
		return review.projectPath?.replace(/\/+$/, '').split('/').pop() ?? '';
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

	function plural(n: number, word: string): string {
		return `${n} ${word}${n === 1 ? '' : 's'}`;
	}

	function endedText(review: SessionReview): string {
		switch (review.endedAs) {
			case 'saidDone': return 'ended: said it was done';
			case 'waitingForYou': return 'ended: waiting for you';
			case 'stoppedByYou': return 'ended: you stopped it';
			default: return 'ended mid-turn';
		}
	}

	function verdictLabel(level: SessionReview['verdict']['level']): string {
		switch (level) {
			case 'check': return 'Check before trusting';
			case 'look': return 'Worth a look';
			case 'passed': return 'Tests passed last';
			default: return 'No rule matched';
		}
	}

	function cost(value: number | null | undefined): string {
		return typeof value === 'number' ? `$${value.toFixed(2)}` : '';
	}

	function lines(added: number | undefined, removed: number | undefined): { added: string; removed: string } | null {
		if (added === undefined && removed === undefined) return null;
		return { added: `+${added ?? 0}`, removed: `−${removed ?? 0}` };
	}

	function listMore(paths: string[] | undefined, shown = 2): string {
		if (!paths || paths.length === 0) return '';
		const names = paths.slice(0, shown).join(', ');
		return paths.length > shown ? `${names} +${paths.length - shown}` : names;
	}

	function commandNote(command: ReviewCommand): string {
		if (command.result === 'unknown') return `result unknown${command.unknownBecause ? ` (${command.unknownBecause.split(' (')[0]})` : ''}`;
		if (command.status === 'error') {
			const exit = command.exitCode !== undefined ? `exit ${command.exitCode}` : 'failed';
			return command.laterPassed ? `${exit}, later passed` : exit;
		}
		if (command.risk === 'rewritesOwnHistory') return 'rewrites own commits';
		return command.status === 'ok' ? 'ok' : 'no result';
	}

	let lastRun = $derived(selected ? (selected.facts.lastTest ?? selected.facts.lastCheck ?? null) : null);
	let lastRunLabel = $derived(selected?.facts.lastCheck && !selected?.facts.lastTest ? 'Last check' : 'Last test run');
	let lastRunText = $derived.by(() => {
		if (!lastRun) return { text: 'none', tone: 'none' };
		const result = lastRun.result ?? (lastRun.status === 'error' ? 'failed' : 'passed');
		if (result === 'unknown') return { text: 'result unknown', tone: 'warn' };
		if (result === 'failed') return { text: 'failed', tone: 'bad' };
		const after = lastRun.editedAfter ?? 0;
		return after > 0
			? { text: `passed, ${plural(after, 'file')} edited after`, tone: 'warn' }
			: { text: 'passed', tone: 'ok' };
	});
	let factsLine = $derived.by(() => {
		if (!selected) return [];
		const f = selected.facts;
		const parts: string[] = [];
		if (f.durationMs !== undefined) parts.push(`${duration(f.durationMs)}${f.activeMs > 0 ? ` (working ${duration(f.activeMs)})` : ''}`);
		parts.push(`waited on you ${f.waits}×${f.waitMs > 0 ? ` (${duration(f.waitMs)})` : ''}`);
		if (typeof f.cost === 'number') parts.push(cost(f.cost));
		parts.push(plural(f.subagents, 'subagent'));
		return parts;
	});

	// ── Actions ──────────────────────────────────────────────────────

	async function toggleReviewed() {
		if (!selected || marking) return;
		marking = true;
		actionError = null;
		const current = selected;
		const index = toReview.findIndex((r) => r.sessionKey === current.sessionKey);
		const next = toReview[index + 1] ?? toReview[index - 1] ?? null;
		const nextKey = current.reviewedAt ? current.sessionKey : (next?.sessionKey ?? current.sessionKey);
		try {
			const updated = await setReviewed(current, !current.reviewedAt);
			if (updated) {
				selectedKey = nextKey;
				closeTimeline();
			} else actionError = 'Marking is not available here.';
		} catch (error) {
			actionError = error instanceof Error ? error.message : String(error);
		} finally {
			marking = false;
		}
	}

	async function markUnflagged() {
		if (marking || unflagged.length === 0) return;
		marking = true;
		actionError = null;
		try {
			const marked = await setManyReviewed(unflagged);
			if (marked === null) actionError = 'Marking is not available here.';
		} catch (error) {
			actionError = error instanceof Error ? error.message : String(error);
		} finally {
			marking = false;
		}
	}

	async function jumpOrOpenFolder() {
		actionError = null;
		try {
			if (liveSession && canJump) await openSession(liveSession);
			else if (selected?.projectPath) await revealInFileManager(selected.projectPath);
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
			// The clipboard can be refused; the command stays in the title.
		}
	}

	async function openTimeline(seq: number | null = null, options: { flag?: number; context?: string } = {}) {
		if (!selected) return;
		const review = selected;
		// Hold the session: a refresh that puts another one on top must not
		// swap the card under the open timeline.
		selectedKey = review.sessionKey;
		timelineOpen = true;
		flagIndex = options.flag ?? null;
		context = options.context ?? null;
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
		void readConversation(review);
	}

	async function readConversation(review: SessionReview) {
		if (conversationKey === review.sessionKey) return;
		conversationKey = review.sessionKey;
		conversation = null;
		conversationError = null;
		try {
			const read = await getConversation(review.sessionId, review.provider, true);
			if (conversationKey === review.sessionKey) conversation = read;
		} catch (error) {
			if (conversationKey === review.sessionKey) conversationError = error instanceof Error ? error.message : String(error);
		}
	}

	function closeTimeline() {
		timelineOpen = false;
		focusId = null;
		inspected = null;
		flagIndex = null;
		context = null;
	}

	function showFlag(index: number) {
		const flag = selected?.flags[index];
		if (flag) void openTimeline(flag.seq, { flag: index });
	}

	function showFile(file: ReviewChangedFile) {
		void openTimeline(file.seq, { context: `Edited ${file.displayPath}${file.edits > 1 ? ` · first of ${file.edits} edits` : ''}` });
	}

	function showCommand(command: ReviewCommand) {
		void openTimeline(command.seq, { context: `Ran ${command.command ?? 'a command'} · ${commandNote(command)}` });
	}

	// The change of the inspected call, from the conversation.
	let pairing = $derived(pairToolCalls(conversation?.messages));
	let change = $derived.by((): { message: Message; result: Message | null } | null => {
		const id = inspected?.callId;
		const messages = conversation?.messages;
		if (!id || !messages) return null;
		const index = messages.findIndex((m) => m.messageType === 'ToolUse' && parseToolUse(m).id === id);
		if (index < 0) return null;
		const resultIndex = pairing.resultFor.get(index);
		return { message: messages[index], result: resultIndex === undefined ? null : messages[resultIndex] };
	});

	// ── Keys ─────────────────────────────────────────────────────────

	function move(delta: number) {
		if (listed.length === 0) return;
		const index = listed.findIndex((r) => r.sessionKey === selected?.sessionKey);
		const next = listed[Math.min(listed.length - 1, Math.max(0, index + delta))];
		if (next) {
			select(next);
			document.querySelector(`[data-review-key="${CSS.escape(next.sessionKey)}"]`)?.scrollIntoView({ block: 'nearest' });
		}
	}

	function stepFlag(delta: number) {
		if (!selected || selected.flags.length === 0) return;
		const count = selected.flags.length;
		const from = flagIndex ?? (delta > 0 ? -1 : 0);
		showFlag((from + delta + count) % count);
	}

	function handleKey(event: KeyboardEvent) {
		if (event.metaKey || event.ctrlKey || event.altKey || event.defaultPrevented) return;
		const target = event.target as HTMLElement | null;
		if (target && (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))) return;
		let handled = true;
		switch (event.key) {
			case 'ArrowDown': case 'j': move(1); break;
			case 'ArrowUp': case 'k': move(-1); break;
			case 'Enter': case 'o':
				if (!timelineOpen) {
					if (selected && selected.flags.length > 0) showFlag(0);
					else void openTimeline();
				} else handled = false;
				break;
			case 'Escape': if (timelineOpen) closeTimeline(); else handled = false; break;
			case 'm': void toggleReviewed(); break;
			case ']': case 'n': stepFlag(1); break;
			case '[': case 'p': stepFlag(-1); break;
			default: handled = false;
		}
		if (handled) event.preventDefault();
	}
</script>

<svelte:window onkeydown={handleKey} />

{#snippet evidence(flag: ReviewFlag)}
	{#if flag.kind === 'claimedSuccess' || flag.kind === 'endedOnFailure'}
		{clock(flag.timestamp)} <b class="bad">{flag.command ?? 'command'}</b> {flag.exitCode !== undefined ? `exited ${flag.exitCode}` : 'failed'}
		{#if flag.editedAfter && flag.editedAfter.length > 0}→ edited {listMore(flag.editedAfter.map(baseName))}{/if}
		→ no passing {flag.title.endsWith('test run') ? 'test run' : 'check'} after
		{#if flag.quote}→ <q>{flag.quote}</q>{/if}
	{:else if flag.kind === 'narrowerRerun'}
		<b class="bad">{flag.earlierCommand}</b> failed → only <b>{flag.command}</b> passed at {clock(flag.timestamp)}
	{:else if flag.kind === 'editedAfterPass'}
		{clock(flag.timestamp)} <b>{flag.command}</b> passed → then edited {listMore(flag.editedAfter)} → no run after
	{:else if flag.kind === 'noTestRun'}
		no test or check run with a known result{#if flag.quote}{' → '}<q>{flag.quote}</q>{/if}
	{:else if flag.kind === 'testsChanged'}
		{clock(flag.timestamp)} edited <span class="out">{listMore(flag.paths)}</span>
		{#if flag.added !== undefined}(<span class="add">+{flag.added}</span> <span class="del">−{flag.removed ?? 0}</span>){/if}
	{:else if flag.kind === 'outsideProject'}
		{clock(flag.timestamp)} edited <span class="out">{flag.path}</span>
		{#if flag.added !== undefined}({lines(flag.added, flag.removed)?.added}{flag.removed ? ` ${lines(flag.added, flag.removed)?.removed}` : ''}){/if}
	{:else if flag.kind === 'sensitiveFile' || flag.kind === 'unrecordedChanges'}
		<span class="out">{listMore(flag.paths, 3)}</span>
	{:else}
		{clock(flag.timestamp)} <b>{flag.command}</b>
	{/if}
{/snippet}

<div class="review">
	<aside class="list" aria-label="Sessions to review">
		<div class="list-head">
			<span>To review · {allToReview.length}</span>
			<button type="button" class="refresh" onclick={() => refreshReviewQueue()} disabled={$reviewLoading} title="Read the sessions again">
				{$reviewLoading ? 'reading…' : `last ${REVIEW_WINDOW_HOURS}h ↻`}
			</button>
		</div>
		{#if allToReview.length > 0}
			<div class="list-tools">
				<button type="button" class="tool" class:on={onlyFlagged} aria-pressed={onlyFlagged} onclick={() => (onlyFlagged = !onlyFlagged)}>
					{onlyFlagged ? '■' : '□'} only flagged
				</button>
				{#if unflagged.length > 0}
					<button type="button" class="tool" onclick={markUnflagged} disabled={marking} title="Mark every session with no flag reviewed">
						mark {unflagged.length} unflagged reviewed
					</button>
				{/if}
			</div>
		{/if}
		{#if $reviewError}
			<div class="list-note bad" role="alert">{$reviewError}</div>
		{:else if $reviewQueue === null && !$reviewLoading}
			<div class="list-note">Review is available in the desktop app.</div>
		{:else if $reviewQueue === null}
			<div class="list-note">Reading recent sessions…</div>
		{:else if toReview.length === 0}
			<div class="list-note">
				{onlyFlagged && allToReview.length > 0
					? 'No flagged session to review.'
					: `Nothing to review. Claude Code and Codex sessions that changed files or ran commands in the last ${REVIEW_WINDOW_HOURS} hours show up here once they end.`}
			</div>
		{/if}
		{#each toReview as review (review.sessionKey)}
			<button type="button" class="item" class:sel={selected?.sessionKey === review.sessionKey} data-review-key={review.sessionKey} onclick={() => select(review)}>
				<span class="r1">
					<span class="ti">{review.title ?? review.sessionId}</span>
					<ProviderBadge provider={review.provider} compact />
				</span>
				<span class="r2">
					{#if review.flags.length > 0}
						<span class:fl={review.verdict.level === 'look'} class:bad={review.verdict.level === 'check'}>▲ {plural(review.flags.length, 'flag')}</span>
					{:else if review.verdict.level === 'passed'}
						<span class="ok">✓ tests passed</span>
					{:else}
						<span>no rule matched</span>
					{/if}
					{#if projectName(review)}<span class="pj">{projectName(review)}</span>{/if}
					<span class="ago">{ago(review.endedAt)}</span>
				</span>
			</button>
		{/each}
		{#if reviewed.length > 0}
			<div class="list-head reviewed-head"><span>Reviewed · {reviewed.length}</span></div>
			{#each reviewed as review (review.sessionKey)}
				<button type="button" class="item done" class:sel={selected?.sessionKey === review.sessionKey} data-review-key={review.sessionKey} onclick={() => select(review)}>
					<span class="r1">
						<span class="ti">{review.title ?? review.sessionId}</span>
						<ProviderBadge provider={review.provider} compact />
					</span>
					<span class="r2">
						<span>✓ reviewed {clock(review.reviewedAt)}</span>
						{#if projectName(review)}<span class="pj">{projectName(review)}</span>{/if}
					</span>
				</button>
			{/each}
		{/if}
	</aside>

	{#if selected && timelineOpen}
		{@const flag = flagIndex !== null ? selected.flags[flagIndex] : null}
		<section class="timeline" aria-label="Timeline">
			<header class="timeline-head">
				<button type="button" class="btn" onclick={closeTimeline} title="Back to the card (Esc)">← Review card</button>
				<span class="timeline-title">{selected.title ?? selected.sessionId}</span>
				<ProviderBadge provider={selected.provider} compact />
			</header>
			{#if flag}
				<div class="banner" class:high={flag.severity === 'high'}>
					<span class="ic" aria-hidden="true">▲</span>
					<div class="banner-text">
						<div class="tt">{flag.title} <span class="of">flag {flagIndex! + 1} of {selected.flags.length}</span></div>
						<div class="ev">{@render evidence(flag)}</div>
					</div>
					{#if selected.flags.length > 1}
						<div class="steps">
							<button type="button" class="btn" onclick={() => stepFlag(-1)} title="Previous flag ([)">‹ prev</button>
							<button type="button" class="btn" onclick={() => stepFlag(1)} title="Next flag (])">next ›</button>
						</div>
					{/if}
				</div>
			{:else if context}
				<div class="banner plain"><div class="banner-text"><div class="ev">{context}</div></div></div>
			{/if}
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
					{#if inspected?.callId}
						<div class="change">
							<div class="sh">Change</div>
							{#if change}
								{#key change.message}<ToolCallRow message={change.message} result={change.result} projectPath={selected.projectPath ?? null} open />{/key}
							{:else if conversationError}
								<div class="list-note">The conversation could not be read: {conversationError}</div>
							{:else if conversation === null}
								<div class="list-note">Reading the conversation…</div>
							{:else}
								<div class="list-note">This call is not in the conversation record.</div>
							{/if}
						</div>
					{/if}
					<TimelineEventInspector event={inspected} model={inspectorModel} bind:tab={inspectorTab} />
				</div>
			</div>
		</section>
	{:else if selected}
		{@const r = selected}
		<section class="card" aria-label="Review card">
			<div class="card-scroll">
				<h2 class="h1"><span class="title">{r.title ?? r.sessionId}</span> <ProviderBadge provider={r.provider} compact /></h2>
				<div class="meta">
					{#if r.projectPath}<span>{homePath(r.projectPath)}</span>{/if}
					{#if r.gitBranch}<span>branch {r.gitBranch}</span>{/if}
					{#if r.startedAt}<span>{clock(r.startedAt)} – {clock(r.endedAt)}</span>{/if}
					<span>{endedText(r)}</span>
				</div>

				<div class="verdict-row">
					<div class={`verdict ${r.verdict.level}`}>
						<span class="k">{verdictLabel(r.verdict.level)}</span>
						<span class="v">{r.verdict.text}</span>
					</div>
					<div class={`lastrun ${lastRunText.tone}`}>
						<span class="k">{lastRunLabel}</span>
						<span class="v">{lastRunText.text}{#if lastRun}{' '}<small>{clock(lastRun.timestamp)}</small>{/if}</span>
					</div>
				</div>
				<div class="facts-line">{factsLine.join(' · ')}</div>

				{#if r.flags.length > 0}
					<div class="sec">
						<div class="sh">Flags <i>click one to open the timeline at that moment</i></div>
						{#each r.flags as flag, index (flag.kind + flag.seq + index)}
							<button type="button" class="flag" class:high={flag.severity === 'high'} onclick={() => showFlag(index)}>
								<span class="ic" aria-hidden="true">▲</span>
								<span class="body">
									<span class="tt">{flag.title}</span>
									<span class="ev">{@render evidence(flag)}</span>
								</span>
								<span class="go" aria-hidden="true">▸</span>
							</button>
						{/each}
					</div>
				{/if}

				<div class="sec cols">
					<div>
						<div class="sh">Edited by the agent <i>{plural(r.files.count, 'file')}{#if r.files.added !== undefined}{' · '}<span class="add">+{r.files.added}</span> <span class="del">−{r.files.removed ?? 0}</span>{/if}</i></div>
						{#if r.files.items.length === 0}<div class="row empty"><span class="p">No file edited with the agent's edit tools.</span></div>{/if}
						{#each filesOpen ? r.files.items : r.files.items.slice(0, SECTION_ROWS) as file (file.path)}
							{@const n = lines(file.added, file.removed)}
							<button type="button" class="row link" title={`${file.path}\nOpen the timeline at this edit`} onclick={() => showFile(file)}>
								<span class="p" class:out={file.outsideProject}>{file.displayPath}</span>
								<span>
									{#if file.deleted}<span class="del">deleted</span>
									{:else if file.created && n}<span class="add">{n.added} new</span>
									{:else if n}<span class="add">{n.added}</span> <span class="del">{n.removed}</span>
									{:else}<span class="x">{plural(file.edits, 'edit')}</span>{/if}
								</span>
							</button>
						{/each}
						{#if r.files.items.length > SECTION_ROWS}
							<button type="button" class="more" onclick={() => (filesOpen = !filesOpen)}>{filesOpen ? 'less' : `${r.files.items.length - SECTION_ROWS} more`}</button>
						{/if}
						{#if r.files.unrecorded && r.files.unrecorded.length > 0}
							<div class="sh sub">Also changed <i>not in the record: shell, installs, subagents</i></div>
							{#each r.files.unrecorded.slice(0, filesOpen ? undefined : SECTION_ROWS) as file (file.displayPath)}
								<div class="row" title={`git status ${file.status}, changed ${clock(file.modifiedAt)}`}>
									<span class="p out">{file.displayPath}</span>
									<span class="x">{file.status} · {clock(file.modifiedAt)}</span>
								</div>
							{/each}
						{/if}
					</div>
					<div>
						<div class="sh">Ran <i>{plural(r.commands.count, 'command')}{#if r.commands.failed > 0}{' · '}<span class="bad">{r.commands.failed} failed</span>{/if}</i></div>
						{#if r.commands.items.length === 0}<div class="row empty"><span class="p">No command run.</span></div>{/if}
						{#each commandsOpen ? r.commands.items : r.commands.items.slice(-SECTION_ROWS) as command (command.seq)}
							<button
								type="button"
								class="row link"
								class:dim={command.laterPassed}
								title={`${command.command ?? ''}\nOpen the timeline at this command`}
								onclick={() => showCommand(command)}
							>
								<span class="p" class:bad={command.status === 'error' && !command.laterPassed} class:fl={command.result === 'unknown' || command.risk !== undefined}>{command.command ?? '(command text not recorded)'}</span>
								<span class="x">{commandNote(command)} · {clock(command.timestamp)}</span>
							</button>
						{/each}
						{#if r.commands.items.length > SECTION_ROWS}
							<button type="button" class="more" onclick={() => (commandsOpen = !commandsOpen)}>{commandsOpen ? 'only the last 5' : `${r.commands.items.length - SECTION_ROWS} earlier`}</button>
						{/if}
					</div>
				</div>
			</div>

			<div class="act">
				<button type="button" class="btn pri" onclick={toggleReviewed} disabled={marking} title="Mark reviewed (m)">{r.reviewedAt ? 'Mark not reviewed' : 'Mark reviewed'}</button>
				<button type="button" class="btn" onclick={() => (r.flags.length > 0 ? showFlag(0) : openTimeline())} title="Open the timeline (Enter)">Open timeline</button>
				{#if canJump}
					<button type="button" class="btn" onclick={jumpOrOpenFolder} title="Bring the session’s terminal or app to the front">Jump to session</button>
				{:else if r.projectPath}
					<button type="button" class="btn" onclick={jumpOrOpenFolder} title={`Open ${homePath(r.projectPath)}`}>Open project folder</button>
				{/if}
				<span class="keys">↑↓ select · ⏎ timeline · m mark</span>
				<button type="button" class="btn icon" onclick={copyCommand} aria-label="Copy the CLI command" title={`Copy: c9watch review ${r.sessionKey}`}>{copied ? '✓' : '⧉'}</button>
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
		padding: 6px 20px 8px;
		text-transform: uppercase;
		display: flex;
		justify-content: space-between;
		align-items: baseline;
	}
	.reviewed-head { margin-top: 14px; }
	.refresh, .tool {
		font: inherit;
		letter-spacing: inherit;
		text-transform: inherit;
		color: var(--text-muted);
		background: none;
		border: 0;
		padding: 0;
		cursor: pointer;
	}
	.refresh:hover:not(:disabled), .tool:hover:not(:disabled) { color: var(--text-primary); }
	.list-tools {
		display: flex;
		justify-content: space-between;
		gap: 10px;
		padding: 0 20px 10px;
		font-family: var(--font-mono);
		font-size: 11px;
		border-bottom: 1px solid var(--border-muted);
	}
	.tool.on { color: var(--text-primary); }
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
		white-space: nowrap;
	}
	.r2 .pj { overflow: hidden; text-overflow: ellipsis; min-width: 0; }
	.r2 .ago { margin-left: auto; }
	.fl, .out { color: var(--accent-amber); }
	.ok { color: var(--accent-green); }
	.bad { color: var(--accent-red); }
	.add { color: #5be3a0; }
	.del { color: #ff7a7a; }

	.card {
		display: flex;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
	}
	.card-scroll {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: 22px 28px 18px;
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
	.verdict-row {
		margin-top: 16px;
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		gap: 10px;
	}
	.verdict, .lastrun {
		padding: 12px 14px;
		border: 1px solid var(--border-default);
	}
	.verdict { display: flex; gap: 12px; align-items: center; }
	.verdict.check { border-color: var(--accent-amber); background: rgba(255, 102, 0, 0.06); }
	.verdict.look { border-color: rgba(255, 102, 0, 0.45); }
	.verdict.passed { border-color: rgba(0, 255, 136, 0.35); }
	.verdict.clear { border-color: var(--border-default); }
	.verdict .k, .lastrun .k {
		font-family: var(--font-mono);
		font-size: 11px;
		letter-spacing: 0.1em;
		text-transform: uppercase;
		white-space: nowrap;
		color: var(--accent-amber);
	}
	.verdict.passed .k { color: var(--accent-green); }
	.verdict.clear .k { color: var(--text-secondary); }
	.verdict .v { color: var(--text-primary); }
	.lastrun { display: flex; flex-direction: column; gap: 4px; min-width: 170px; }
	.lastrun .k { color: var(--text-muted); }
	.lastrun .v { font-family: var(--font-mono); font-size: 13px; white-space: nowrap; }
	.lastrun.bad { border-color: rgba(255, 60, 60, 0.5); }
	.lastrun.bad .v { color: var(--accent-red); }
	.lastrun.warn .v { color: var(--accent-amber); }
	.lastrun.ok .v { color: var(--accent-green); }
	.lastrun.none .v { color: var(--text-muted); }
	.lastrun small { color: var(--text-muted); font-size: 11px; }
	.facts-line {
		margin-top: 8px;
		font-family: var(--font-mono);
		font-size: 11.5px;
		color: var(--text-muted);
	}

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
	.sh.sub { margin-top: 14px; }
	.sh i { font-style: normal; color: var(--text-secondary); text-transform: none; letter-spacing: 0.03em; }
	.flag {
		display: grid;
		grid-template-columns: 16px 1fr auto;
		gap: 10px;
		width: 100%;
		text-align: left;
		font: inherit;
		color: inherit;
		padding: 9px 12px;
		border: 1px solid var(--border-muted);
		border-left: 2px solid var(--accent-amber);
		background: var(--bg-elevated);
		margin-bottom: 6px;
		align-items: baseline;
		cursor: pointer;
	}
	.flag:hover { border-color: var(--border-default); border-left-color: var(--accent-amber); background: var(--bg-card); }
	.flag.high, .flag.high:hover { border-left-color: var(--accent-red); }
	.flag .body { display: block; min-width: 0; }
	.flag .ic, .banner .ic { color: var(--accent-amber); }
	.flag.high .ic, .banner.high .ic { color: var(--accent-red); }
	.tt { display: block; font-weight: 500; }
	.ev {
		display: block;
		margin-top: 3px;
		font-family: var(--font-mono);
		font-size: 11.5px;
		color: var(--text-secondary);
		line-height: 1.5;
		overflow-wrap: anywhere;
	}
	.ev q { color: var(--text-description); }
	.ev b { font-weight: 600; }
	.go { font-family: var(--font-mono); color: var(--text-muted); }
	.flag:hover .go { color: var(--text-primary); }

	.cols { display: grid; grid-template-columns: 1fr 1fr; gap: 28px; }
	.row {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		gap: 10px;
		width: 100%;
		font-family: var(--font-mono);
		font-size: 12px;
		padding: 4px 0;
		color: var(--text-description);
		background: none;
		border: 0;
		text-align: left;
	}
	.row.link { cursor: pointer; }
	.row.link:hover .p { color: var(--text-primary); text-decoration: underline; text-underline-offset: 3px; }
	.row.dim { opacity: 0.55; }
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

	.act {
		display: flex;
		gap: 10px;
		align-items: center;
		padding: 12px 28px;
		border-top: 1px solid var(--border-muted);
		background: var(--bg-primary, #000);
	}
	.keys { margin-left: auto; font-family: var(--font-mono); font-size: 11px; color: var(--text-muted); white-space: nowrap; }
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
		white-space: nowrap;
	}
	.btn:hover:not(:disabled) { border-color: var(--text-primary); }
	.btn:disabled { color: var(--text-muted); cursor: default; }
	.btn.pri { background: var(--text-primary); color: #000; border-color: var(--text-primary); }
	.btn.pri:disabled { opacity: 0.6; }
	.btn.icon { width: 32px; height: 32px; padding: 0; text-align: center; letter-spacing: 0; font-size: 14px; color: var(--text-secondary); }
	.action-error { padding: 0 28px 12px; color: var(--accent-red); font-family: var(--font-mono); font-size: 12px; }

	.timeline { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
	.timeline-head {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 12px 20px;
		border-bottom: 1px solid var(--border-muted);
	}
	.timeline-title { font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.banner {
		display: grid;
		grid-template-columns: 16px minmax(0, 1fr) auto;
		gap: 10px;
		align-items: baseline;
		padding: 10px 20px;
		border-bottom: 1px solid var(--border-muted);
		border-left: 2px solid var(--accent-amber);
		background: var(--bg-elevated);
	}
	.banner.high { border-left-color: var(--accent-red); }
	.banner.plain { grid-template-columns: 1fr; border-left-color: var(--border-default); }
	.banner .of { margin-left: 8px; font-family: var(--font-mono); font-size: 11px; font-weight: 400; color: var(--text-muted); }
	.banner .steps { display: flex; gap: 6px; }
	.banner .steps .btn { padding: 5px 10px; }
	.timeline-body { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) 420px; }
	.timeline-list { min-height: 0; overflow: hidden; display: flex; flex-direction: column; }
	.timeline-inspector { border-left: 1px solid var(--border-muted); min-height: 0; overflow-y: auto; }
	.change { padding: 12px 14px; border-bottom: 1px solid var(--border-muted); }
	.change .list-note { padding: 4px 0; }

	@media (max-width: 900px) {
		.review { grid-template-columns: 240px 1fr; }
		.card-scroll { padding: 18px 20px; }
		.act { padding: 10px 20px; flex-wrap: wrap; }
		.keys { display: none; }
		.verdict-row { grid-template-columns: 1fr; }
		.cols { grid-template-columns: 1fr; gap: 12px; }
		.timeline-body { grid-template-columns: 1fr; }
		.timeline-inspector { display: none; }
	}
</style>
