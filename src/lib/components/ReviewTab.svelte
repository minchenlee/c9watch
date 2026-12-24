<script lang="ts">
	import Icon from '$lib/components/ui/Icon.svelte';
	// REVIEW tab: the sessions to review (left) and the review card of the
	// selected one (right). The card's flags are rules over the session's
	// records (`c9watch review`), never a model's judgement, and no flag is
	// not a pass. "Open timeline", a flag, a file or a command swap the card
	// for the session's timeline at that moment, with the call's change
	// (diff or output) beside it when the conversation holds it. A file, or
	// "Changes", opens what the session changed in git, file by file.
	import { onMount, tick } from 'svelte';
	import TreeRails from './TreeRails.svelte';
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
	import { PROVIDERS, canSessionAction, matchesProvider, providerHas, sessionKeyOf } from '$lib/provider';
	import { sessionDisplayTitle } from '$lib/session-utils';
	import { inspectTimelineEvent, timelineFromActivity, type InspectorTabId, type TimelineEvent } from '$lib/timeline';
	import { parseToolUse, pairToolCalls } from '$lib/tool-calls';
	import ProviderBadge from './ProviderBadge.svelte';
	import SessionTimelineList from './SessionTimelineList.svelte';
	import TimelineEventInspector from './TimelineEventInspector.svelte';
	import ToolCallRow from './ToolCallRow.svelte';
	import ChangesView from './ChangesView.svelte';
	import { treeListRows, type TreeListRow } from '$lib/history-tree';
	import { aboutOf, bySubagent, commandNote, commandTone, failedHow, lastRunText, missingAfter, noteGroups, passedWhat, verdictParts, withResults } from '$lib/review-text';
	import { worktreeLabel } from '$lib/project-group';

	/** Rows a card section shows before "more". */
	const SECTION_ROWS = 5;

	let selectedKey = $state<string | null>(null);
	/** The tree whose roll-up card is shown (its root key), instead of a
	 *  session's own card. */
	let treeRoot = $state<string | null>(null);
	let onlyFlagged = $state(false);
	let filesOpen = $state(false);
	let commandsOpen = $state(false);
	let copied = $state(false);
	let marking = $state(false);
	let actionError = $state<string | null>(null);
	/** A ▲ on Monitor or History asked for this session: shown even when
	 *  the list's filters hide it. */
	let requestedKey = $state<string | null>(null);
	/** "Mark N unflagged reviewed" waits for a confirm. */
	let confirmBulk = $state(false);
	/** The last mark, for Undo. */
	let undo = $state.raw<{ text: string; reviews: SessionReview[] } | null>(null);
	let undoTimer: ReturnType<typeof setTimeout> | null = null;
	// The card's scroll position, kept while the timeline or changes are open.
	let cardScroll = $state<HTMLDivElement>();
	let savedScroll = 0;
	let timelineList = $state<{ step: (delta: number) => Promise<void> }>();
	/** The groups of notes that are open, by key. */
	let openNotes = $state<string[]>([]);
	// Changes view of the selected session.
	let changesOpen = $state(false);
	let changesPath = $state<string | null>(null);
	let changesSeq = $state<number | null>(null);
	let changesScope = $state<'session' | 'edit' | null>(null);
	/** Set when the timeline was opened from Changes: Esc goes back there. */
	let changesReturn = $state<{ path: string | null; seq: number | null; scope: 'session' | 'edit' } | null>(null);
	let changesView = $state<{ moveFile: (d: number) => void; moveEdit: (d: number) => void; toggleScope: () => void; openEditor: () => Promise<void>; diffFile: () => void; position: () => { path: string | null; seq: number | null; scope: 'session' | 'edit' } }>();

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
	/** The event it was opened at for one of these two. More than one flag or
	 *  command can point at it: all that a subagent did do. */
	let openedAt: string | null = null;
	// The conversation, read once per session, for the calls' changes.
	let conversation = $state.raw<Conversation | null>(null);
	let conversationKey = $state<string | null>(null);
	/** The card version (`sessionKey@endedAt`) the activity was read for:
	 *  a session that gained records reads its timeline again. */
	let activityKey: string | null = null;
	let conversationError = $state<string | null>(null);

	onMount(() => {
		void refreshReviewQueue();
	});

	// A ▲ on Monitor or History asks for one session's card.
	$effect(() => {
		const wanted = $reviewRequest;
		if (!wanted) return;
		selectedKey = wanted;
		requestedKey = wanted;
		filesOpen = false;
		commandsOpen = false;
		openNotes = [];
		actionError = null;
		closeTimeline();
		reviewRequest.set(null);
	});

	let shownProvider = $derived((review: SessionReview) => matchesProvider(review, $providerFilter));
	let allToReview = $derived(($reviewQueue?.toReview ?? []).filter(shownProvider));
	let toReview = $derived(onlyFlagged ? allToReview.filter((review) => review.flags.length > 0) : allToReview);
	let unflagged = $derived(allToReview.filter((review) => review.flags.length === 0));
	let reviewed = $derived(($reviewQueue?.reviewed ?? []).filter(shownProvider));
	const startedMs = (review: SessionReview) => Date.parse(review.startedAt ?? review.endedAt ?? '') || 0;
	let toReviewRows = $derived(treeListRows(toReview, (r) => r.sessionKey, (r) => r.tree, startedMs));
	let reviewedRows = $derived(treeListRows(reviewed, (r) => r.sessionKey, (r) => r.tree, startedMs));
	let listed = $derived([...toReviewRows.map((row) => row.item), ...reviewedRows.map((row) => row.item)]);
	/** Flags across the listed members of each tree, for its top row. */
	let treeFlagged = $derived.by(() => {
		const out = new Map<string, { flagged: number; total: number }>();
		for (const review of everything) {
			const root = review.tree?.root;
			if (!root) continue;
			const t = out.get(root) ?? { flagged: 0, total: 0 };
			t.total++;
			if (review.flags.length > 0) t.flagged++;
			out.set(root, t);
		}
		return out;
	});
	/** Keys of the list rows that open a tree's roll-up card. */
	let topRoots = $derived(new Map([...toReviewRows, ...reviewedRows].filter((row) => row.top).map((row) => [row.item.sessionKey, row.top!.root])));
	/** The tree a member card was opened from: Esc goes back to it. */
	let treeReturn = $state<string | null>(null);
	let everything = $derived([...($reviewQueue?.toReview ?? []), ...($reviewQueue?.reviewed ?? [])]);
	// The card shown: the one picked, if the list shows it (or a ▲ asked for
	// it), else the first to review. With nothing to review, none: the
	// right side says so instead of showing a card the list does not.
	let selected = $derived(
		listed.find((review) => review.sessionKey === selectedKey) ??
			(requestedKey !== null && requestedKey === selectedKey ? everything.find((review) => review.sessionKey === requestedKey) : undefined) ??
			toReview[0] ??
			null
	);
	// The roll-up card's sessions: every listed session of the tree, reviewed
	// ones included, root first.
	let treeRows = $derived.by((): TreeListRow<SessionReview>[] => {
		if (!treeRoot) return [];
		const members = everything.filter((review) => review.tree?.root === treeRoot);
		return members.length > 1 ? treeListRows(members, (r) => r.sessionKey, (r) => r.tree, startedMs) : [];
	});
	let treeView = $derived(treeRows.length > 1);
	let liveSession = $derived(selected ? ($sessions.find((s) => sessionKeyOf(s) === selected.sessionKey) ?? null) : null);
	/** The title Monitor shows for a live session, so both read the same. */
	let liveTitle = $derived(liveSession ? sessionDisplayTitle(liveSession) || null : null);
	/** The harnesses with review cards. */
	const covered = PROVIDERS.filter((p) => providerHas(p.id, 'review')).map((p) => p.filterLabel);
	let unsupportedFilter = $derived($providerFilter !== 'all' && !providerHas($providerFilter, 'review'));
	let marked = $derived.by(() => {
		const titles = new Map<string, string>();
		for (const { seq, title } of selected?.flags ?? []) {
			const before = titles.get(`activity-${seq}`);
			titles.set(`activity-${seq}`, before ? `${before}\n${title}` : title);
		}
		return titles;
	});
	let canJump = $derived(liveSession !== null && canSessionAction(liveSession, 'open'));
	let timelineEvents = $derived(withResults(timelineFromActivity(activity).events, selected?.commands.items ?? []));
	let inspectorModel = $derived(inspected ? inspectTimelineEvent(inspected) : null);

	function select(review: SessionReview) {
		if (review.sessionKey === selected?.sessionKey && !treeView) return;
		treeReturn = null;
		treeRoot = null;
		selectedKey = review.sessionKey;
		requestedKey = null;
		filesOpen = false;
		commandsOpen = false;
		openNotes = [];
		actionError = null;
		savedScroll = 0;
		closeTimeline();
		closeChanges();
	}

	/** Show the roll-up card of the tree `review` leads in the list. */
	function openTree(root: string, review: SessionReview) {
		treeReturn = null;
		selectedKey = review.sessionKey;
		requestedKey = null;
		treeRoot = root;
		actionError = null;
		closeTimeline();
		closeChanges();
	}

	// ── Tree roll-up ─────────────────────────────────────────────────

	let treeSummary = $derived.by(() => {
		const reviews = treeRows.map((row) => row.item);
		const flagged = reviews.filter((r) => r.flags.length > 0).length;
		const costs = reviews.map((r) => r.facts.cost).filter((c): c is number => typeof c === 'number');
		const starts = reviews.map((r) => Date.parse(r.startedAt ?? '')).filter((t) => !isNaN(t));
		const ends = reviews.map((r) => Date.parse(r.endedAt ?? '')).filter((t) => !isNaN(t));
		const folders = new Set(reviews.map((r) => r.projectPath).filter(Boolean));
		const files = reviews.flatMap((r) => r.files.items.map((file) => ({ file, review: r })));
		return {
			reviews,
			flagged,
			flags: reviews.reduce((n, r) => n + r.flags.length, 0),
			open: reviews.filter((r) => !r.reviewedAt),
			cost: costs.length ? costs.reduce((a, b) => a + b, 0) : null,
			from: starts.length ? new Date(Math.min(...starts)).toISOString() : undefined,
			to: ends.length ? new Date(Math.max(...ends)).toISOString() : undefined,
			folders: folders.size,
			files,
			added: files.reduce((n, f) => n + (f.file.added ?? 0), 0),
			removed: files.reduce((n, f) => n + (f.file.removed ?? 0), 0)
		};
	});

	async function markTree() {
		const open = treeSummary.open;
		if (marking || open.length === 0) return;
		marking = true;
		actionError = null;
		// Next: the first row to review after the tree, as `m` on one session.
		const root = treeRoot;
		const rows = toReviewRows;
		const last = rows.reduce((at, row, i) => (row.root === root ? i : at), -1);
		// A tree's top row or a lone session, never a member inside another tree.
		const leads = (row: (typeof rows)[number]) => row.root !== root && (row.top !== null || row.root === null);
		const next = rows.slice(last + 1).find(leads) ?? [...rows].reverse().find(leads) ?? null;
		try {
			const done = await setManyReviewed(open);
			if (done === null) actionError = 'Marking is not available here.';
			else {
				offerUndo(`Marked ${plural(open.length, 'session')} of the tree reviewed.`, open);
				if (next?.top) openTree(next.top.root, next.item);
				else if (next) select(next.item);
			}
		} catch (error) {
			actionError = error instanceof Error ? error.message : String(error);
		} finally {
			marking = false;
		}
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

	/** Monitor's title while the session is live, else History's. */
	function titleOf(review: SessionReview): string {
		const live = $sessions.find((s) => sessionKeyOf(s) === review.sessionKey);
		return (live ? sessionDisplayTitle(live) : '') || review.title || review.sessionId;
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

	function endedText(review: SessionReview, live: boolean): string {
		// A live session can start another turn, so say how the last one ended.
		const lead = live ? 'last turn' : 'ended';
		switch (review.endedAs) {
			case 'saidDone': return `${lead}: said it was done`;
			case 'waitingForYou': return `${lead}: waiting for you`;
			case 'stoppedByYou': return `${lead}: you stopped it`;
			default: return live ? 'last turn: stopped mid-turn' : 'ended mid-turn';
		}
	}

	function verdictLabel(level: SessionReview['verdict']['level'], passed: 'tests' | 'check' = 'tests'): string {
		switch (level) {
			case 'check': return 'Check before trusting';
			case 'look': return 'Worth a look';
			case 'passed': return passed === 'tests' ? 'Tests passed last' : 'Check passed last';
			default: return 'No flags';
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
		const order = toReviewRows.map((row) => row.item);
		const index = order.findIndex((r) => r.sessionKey === current.sessionKey);
		const next = order[index + 1] ?? order[index - 1] ?? null;
		const nextKey = current.reviewedAt ? current.sessionKey : (next?.sessionKey ?? current.sessionKey);
		try {
			const marking = !current.reviewedAt;
			const updated = await setReviewed(current, marking);
			if (updated) {
				selectedKey = nextKey;
				savedScroll = 0;
				closeTimeline();
				closeChanges();
				if (marking) offerUndo(`Marked “${titleOf(current)}” reviewed.`, [current]);
			} else actionError = 'Marking is not available here.';
		} catch (error) {
			actionError = error instanceof Error ? error.message : String(error);
		} finally {
			marking = false;
		}
	}

	function offerUndo(text: string, reviews: SessionReview[]) {
		if (undoTimer) clearTimeout(undoTimer);
		undo = { text, reviews };
		undoTimer = setTimeout(() => (undo = null), 10_000);
	}

	async function undoMark() {
		const last = undo;
		if (!last) return;
		undo = null;
		actionError = null;
		try {
			for (const review of last.reviews) await setReviewed({ ...review, reviewedAt: new Date().toISOString() }, false);
			selectedKey = last.reviews[0]?.sessionKey ?? selectedKey;
		} catch (error) {
			actionError = error instanceof Error ? error.message : String(error);
		}
	}

	async function markUnflagged() {
		if (marking || unflagged.length === 0) return;
		confirmBulk = false;
		marking = true;
		actionError = null;
		const batch = [...unflagged];
		try {
			const marked = await setManyReviewed(batch);
			if (marked === null) actionError = 'Marking is not available here.';
			else offerUndo(`Marked ${plural(batch.length, 'session')} with no flag reviewed.`, batch);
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

	async function copyTreeCommand(lead: SessionReview) {
		try {
			await navigator.clipboard.writeText(`c9watch review ${lead.sessionKey} --tree`);
			copied = true;
			setTimeout(() => (copied = false), 1500);
		} catch {
			// The clipboard can be refused; the command stays in the title.
		}
	}

	function rememberScroll() {
		if (!timelineOpen && !changesOpen && cardScroll) savedScroll = cardScroll.scrollTop;
	}

	async function restoreScroll() {
		await tick();
		if (cardScroll) cardScroll.scrollTop = savedScroll;
	}

	function openChanges(options: { path?: string | null; seq?: number | null; scope?: 'session' | 'edit' | null } = {}) {
		if (!selected) return;
		if (!timelineOpen) rememberScroll();
		selectedKey = selected.sessionKey;
		timelineOpen = false;
		changesOpen = true;
		changesPath = options.path ?? null;
		changesSeq = options.seq ?? null;
		changesScope = options.scope ?? null;
		void loadActivity(selected);
		void readConversation(selected);
	}

	function closeChanges(restore = false) {
		if (!changesOpen) return;
		changesOpen = false;
		changesPath = null;
		changesSeq = null;
		changesScope = null;
		if (restore) void restoreScroll();
	}

	function versionOf(review: SessionReview): string {
		return `${review.sessionKey}@${review.endedAt ?? ''}`;
	}

	async function loadActivity(review: SessionReview) {
		const version = versionOf(review);
		if (activity && activityKey === version) return;
		activityKey = version;
		activity = null;
		activityError = null;
		try {
			const read = await getSessionActivity(review.sessionId, review.provider);
			if (activityKey !== version) return;
			activity = read;
			if (!read) activityError = 'The timeline is not available here.';
		} catch (error) {
			if (activityKey === version) activityError = error instanceof Error ? error.message : String(error);
		}
	}

	async function openTimeline(seq: number | null = null, options: { flag?: number; context?: string; fromChanges?: boolean } = {}) {
		if (!selected) return;
		const review = selected;
		changesReturn = options.fromChanges ? (changesView?.position() ?? null) : null;
		if (!changesOpen) rememberScroll();
		changesOpen = false;
		// Hold the session: a refresh that puts another one on top must not
		// swap the card under the open timeline.
		selectedKey = review.sessionKey;
		timelineOpen = true;
		flagIndex = options.flag ?? null;
		context = options.context ?? null;
		openedAt = null;
		focusId = null;
		inspected = null;
		inspectorTab = 'summary';
		await loadActivity(review);
		if (selected?.sessionKey !== review.sessionKey) return;
		// A flag about the end of the session ("no test run") points past
		// the last event: show the last one.
		const last = activity?.events.at(-1)?.seq;
		const at = seq !== null && last !== undefined && seq > last ? last : seq;
		focusId = at === null ? null : `activity-${at}`;
		if (flagIndex !== null || context !== null) openedAt = focusId;
		void readConversation(review);
	}

	async function readConversation(review: SessionReview) {
		const version = versionOf(review);
		if (conversationKey === version) return;
		conversationKey = version;
		conversation = null;
		conversationError = null;
		try {
			const read = await getConversation(review.sessionId, review.provider, true);
			if (conversationKey === version) conversation = read;
		} catch (error) {
			if (conversationKey === version) conversationError = error instanceof Error ? error.message : String(error);
		}
	}

	function closeTimeline(restore = false) {
		const back = restore && timelineOpen ? changesReturn : null;
		changesReturn = null;
		if (back) {
			// Opened from Changes: go back to the same file and edit.
			openChanges(back);
			focusId = null;
			inspected = null;
			flagIndex = null;
			context = null;
			return;
		}
		if (restore && timelineOpen) void restoreScroll();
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

	function showNote(note: ReviewFlag) {
		void openTimeline(note.seq, { context: [note.title, ...aboutOf(note).slice(0, 1)].join(' · ') });
	}

	function toggleNotes(key: string) {
		openNotes = openNotes.includes(key) ? openNotes.filter((k) => k !== key) : [...openNotes, key];
	}

	function showFile(file: ReviewChangedFile) {
		openChanges({ path: file.path, seq: file.seq });
	}

	/** The inspected event: the flag banner follows it, so it never names
	 *  a flag the selected call is not. */
	function inspect(event: TimelineEvent | null) {
		inspected = event;
		if (!event || !selected || event.id === openedAt) return;
		openedAt = null;
		const index = selected.flags.findIndex((flag) => `activity-${flag.seq}` === event.id);
		if (index >= 0) {
			flagIndex = index;
			context = null;
		} else if (flagIndex !== null && `activity-${selected.flags[flagIndex]?.seq}` !== event.id) {
			flagIndex = null;
			context = null;
		}
	}

	function showCommand(command: ReviewCommand) {
		const ran = `Ran ${command.command ?? 'a command'}`;
		void openTimeline(command.seq, { context: [ran, commandNote(command, true), bySubagent(command)].filter(Boolean).join(' · ') });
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
			const root = topRoots.get(next.sessionKey);
			// Stepping onto a tree's top row shows the tree, as a click does;
			// stepping again from the tree goes to the top's own row first.
			if (root && !(treeView && next.sessionKey === selected?.sessionKey)) openTree(root, next);
			else select(next);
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
		if (confirmBulk && event.key === 'Escape') {
			confirmBulk = false;
			event.preventDefault();
			return;
		}
		if (changesOpen) {
			switch (event.key) {
				case 'ArrowDown': case 'j': changesView?.moveFile(1); break;
				case 'ArrowUp': case 'k': changesView?.moveFile(-1); break;
				case 'ArrowRight': case 'l': changesView?.moveEdit(1); break;
				case 'ArrowLeft': case 'h': changesView?.moveEdit(-1); break;
				case 's': changesView?.toggleScope(); break;
				case 'o': void changesView?.openEditor(); break;
				case 'd': changesView?.diffFile(); break;
				case 'Escape': closeChanges(true); break;
				case 'm': void toggleReviewed(); break;
				case 'z': if (undo) void undoMark(); else handled = false; break;
				default: handled = false;
			}
			if (handled) event.preventDefault();
			return;
		}
		switch (event.key) {
			case 'ArrowDown': case 'j': if (timelineOpen) void timelineList?.step(1); else move(1); break;
			case 'ArrowUp': case 'k': if (timelineOpen) void timelineList?.step(-1); else move(-1); break;
			case 'Enter': case 'o':
				if (!timelineOpen) {
					if (selected && selected.flags.length > 0) showFlag(0);
					else void openTimeline();
				} else handled = false;
				break;
			case 'c': if (!timelineOpen) openChanges(); else handled = false; break;
			case 'Escape':
				if (timelineOpen) closeTimeline(true);
				else if (treeReturn && !treeView) {
					const lead = everything.find((r) => r.tree?.root === treeReturn && topRoots.has(r.sessionKey));
					if (lead) openTree(treeReturn, lead);
					else handled = false;
				} else handled = false;
				break;
			case 'm': if (treeView) void markTree(); else void toggleReviewed(); break;
			case 'z': if (undo) void undoMark(); else handled = false; break;
			case ']': case 'n': stepFlag(1); break;
			case '[': case 'p': stepFlag(-1); break;
			default: handled = false;
		}
		if (handled) event.preventDefault();
	}

	/** Where the REVIEW list draws its tree lines (px): trunks sit 8px left of the parent's text, so they never cross its second line; kids indent 16px a level. */
	const LIST_RAIL = { base: 12, step: 16, reach: 20, mid: 17, opens: 32 };
</script>

<svelte:window onkeydown={handleKey} />

<!-- Marks what a subagent did. The timeline shows only the subagent. -->
{#snippet by(item: { subagent?: string })}{#if item.subagent}<span class="chip" title={bySubagent(item)}>subagent</span>{/if}{/snippet}

<!-- What the run printed about its result. -->
{#snippet printed(flag: ReviewFlag)}{#if flag.resultLine}{' '}<span class="said">({flag.resultLine})</span>{/if}{/snippet}

{#snippet evidence(flag: ReviewFlag)}
	{#if flag.kind === 'claimedSuccess' || flag.kind === 'endedOnFailure'}
		{clock(flag.timestamp)} {@render by(flag)} <b class="bad">{flag.command ?? 'command'}</b> {failedHow(flag)}{@render printed(flag)}
		{#if flag.editedAfter && flag.editedAfter.length > 0}→ edited {listMore(flag.editedAfter.map(baseName))}{/if}
		→ {missingAfter(flag)}
		{#if flag.quote}→ <q>{flag.quote}</q>{/if}
	{:else if flag.kind === 'narrowerRerun'}
		<b class="bad">{flag.earlierCommand}</b> failed → only {@render by(flag)} <b>{flag.command}</b> passed at {clock(flag.timestamp)}{@render printed(flag)}
	{:else if flag.kind === 'editedAfterPass'}
		{clock(flag.timestamp)} {@render by(flag)} <b>{flag.command}</b> passed{@render printed(flag)} → then edited {listMore(flag.editedAfter)} → no run after
	{:else if flag.kind === 'noTestRun'}
		no test or check ran in the record{#if flag.quote}{' → '}<q>{flag.quote}</q>{/if}
	{:else if flag.kind === 'testsChanged' && !flag.command}
		{clock(flag.timestamp)} {@render by(flag)} edited <span class="out">{listMore(flag.paths)}</span>
		{#if flag.added !== undefined}(<span class="add">+{flag.added}</span> <span class="del">−{flag.removed ?? 0}</span>){/if}
	{:else if flag.kind === 'secretAccess'}
		{clock(flag.timestamp)} {@render by(flag)}
		{#if flag.command}<b>{flag.command}</b>{:else}<span class="out">{listMore(flag.paths, 3)}</span>{/if}
		{#if flag.command && flag.paths && flag.paths.length > 1}→ also <span class="out">{listMore(flag.paths.slice(1), 3)}</span>{/if}
		{#if flag.custom}<span class="chip mine">your rule</span>{/if}
	{:else if flag.kind === 'dangerousCommand'}
		{clock(flag.timestamp)} {@render by(flag)} <b>{flag.command}</b>
		{#if flag.paths && flag.paths.length > 0}→ <span class="out">{listMore(flag.paths, 3)}</span>{/if}
		{#if flag.custom}<span class="chip mine">your rule</span>{/if}
	{:else}
		{clock(flag.timestamp)} {@render by(flag)} <b>{flag.command}</b>
	{/if}
{/snippet}

<div class="review">
	<aside class="list" aria-label="Sessions to review">
		<div class="list-head">
			<span>To review · {allToReview.length} <i class="window">last {REVIEW_WINDOW_HOURS}h</i></span>
			<button type="button" class="refresh-btn" onclick={() => refreshReviewQueue()} disabled={$reviewLoading} title="Read the sessions again">
				{#if $reviewLoading}reading…{:else}<Icon name="refresh" size={11} />Refresh{/if}
			</button>
		</div>
		{#if $reviewQueue?.storeError}
			<div class="list-note bad store-error" role="alert">
				The reviewed list could not be read, so every session shows as to review and marking is off until it is fixed: {$reviewQueue.storeError}
			</div>
		{/if}
		{#if allToReview.length > 0}
			<div class="list-tools">
				<button type="button" class="tool" class:on={onlyFlagged} aria-pressed={onlyFlagged} onclick={() => (onlyFlagged = !onlyFlagged)}>
					{onlyFlagged ? '■' : '□'} only flagged
				</button>
				{#if unflagged.length > 0}
					<button type="button" class="tool" onclick={() => (confirmBulk = !confirmBulk)} disabled={marking} aria-expanded={confirmBulk} title="Mark every session with no flag reviewed">
						mark {unflagged.length} unflagged reviewed…
					</button>
				{/if}
			</div>
			{#if confirmBulk && unflagged.length > 0}
				<div class="confirm" role="group" aria-label="Mark these reviewed">
					<div class="confirm-text">Mark {plural(unflagged.length, 'session')} with no flag reviewed?</div>
					<ul>
						{#each unflagged as review (review.sessionKey)}<li>{titleOf(review)}</li>{/each}
					</ul>
					<div class="confirm-act">
						<button type="button" class="btn pri" onclick={markUnflagged} disabled={marking}>Mark {unflagged.length} reviewed</button>
						<button type="button" class="btn" onclick={() => (confirmBulk = false)}>Cancel</button>
					</div>
				</div>
			{/if}
		{/if}
		{#if $reviewError}
			<div class="list-note bad" role="alert">{$reviewError}</div>
		{:else if $reviewQueue === null && !$reviewLoading}
			<div class="list-note">Review is available in the desktop app.</div>
		{:else if $reviewQueue === null}
			<div class="list-note">Reading recent sessions…</div>
		{:else if toReview.length === 0}
			<div class="list-note">
				{unsupportedFilter
					? `Review covers ${covered.join(' and ')} sessions only. Pick All, ${covered.join(' or ')} in Show.`
					: onlyFlagged && allToReview.length > 0
						? 'No flagged session to review.'
						: `Nothing to review. ${covered.join(' and ')} sessions that changed files or ran commands in the last ${REVIEW_WINDOW_HOURS} hours show up here once they end.`}
			</div>
		{/if}
		{#each toReviewRows as row, i (row.item.sessionKey)}
			{@const review = row.item}
			{@const top = row.top}
			<button
				type="button"
				class="item"
				class:kid={row.depth > 0}
				style:--depth={row.depth}
				class:sel={top ? (treeView ? treeRoot === top.root : selected?.sessionKey === review.sessionKey) : !treeView && selected?.sessionKey === review.sessionKey}
				class:tree-open={!!top && treeView && treeRoot === top.root}
				data-review-key={review.sessionKey}
				onclick={() => (top ? openTree(top.root, review) : select(review))}
				title={top ? 'Show the whole tree; its sessions are listed under it' : undefined}
			>
				<TreeRails depth={row.depth} last={row.last} rails={row.rails} base={LIST_RAIL.base} step={LIST_RAIL.step} reach={LIST_RAIL.reach} mid={LIST_RAIL.mid} gap={1} opens={(toReviewRows[i + 1]?.depth ?? 0) > 0 ? LIST_RAIL.opens : false} inferred={!!review.tree?.inferred && row.depth > 0} />
				<span class="r1">
					<span class="ti">{titleOf(review)}</span>
					{#if top}<span class="tree-chip">Tree · {top.count}</span>{:else}<ProviderBadge provider={review.provider} compact />{/if}
				</span>
				<span class="r2">
					{#if top && (treeFlagged.get(top.root)?.flagged ?? 0) > 0}
						{@const tf = treeFlagged.get(top.root)!}
						<span class="bad" title="Sessions of the tree with flags">▲ {tf.flagged} of {tf.total} flagged</span>
					{:else if top}
						<span>no flag in the tree</span>
					{:else if review.flags.length > 0}
						<span class:fl={review.verdict.level === 'look'} class:bad={review.verdict.level === 'check'}>▲ {plural(review.flags.length, 'flag')}</span>
					{:else if review.verdict.level === 'passed'}
						<span class="ok">✓ {passedWhat(review)} passed</span>
					{:else}
						<span>no flags</span>
					{/if}
					{#if projectName(review)}<span class="pj">{projectName(review)}</span>{/if}
					<span class="ago">{ago(review.endedAt)}</span>
				</span>
			</button>
		{/each}
		{#if reviewed.length > 0}
			<div class="list-head reviewed-head"><span>Reviewed · {reviewed.length}</span></div>
			{#each reviewedRows as row, i (row.item.sessionKey)}
				{@const review = row.item}
				<button type="button" class="item done" class:kid={row.depth > 0} style:--depth={row.depth} class:sel={row.top ? treeView && treeRoot === row.top.root : !treeView && selected?.sessionKey === review.sessionKey} data-review-key={review.sessionKey} onclick={() => (row.top ? openTree(row.top.root, review) : select(review))}>
					<TreeRails depth={row.depth} last={row.last} rails={row.rails} base={LIST_RAIL.base} step={LIST_RAIL.step} reach={LIST_RAIL.reach} mid={LIST_RAIL.mid} gap={1} opens={(reviewedRows[i + 1]?.depth ?? 0) > 0 ? LIST_RAIL.opens : false} inferred={!!review.tree?.inferred && row.depth > 0} />
					<span class="r1">
						<span class="ti">{titleOf(review)}</span>
						{#if row.top}<span class="tree-chip">Tree · {row.top.count}</span>{:else}<ProviderBadge provider={review.provider} compact />{/if}
					</span>
					<span class="r2">
						<span>✓ reviewed {clock(review.reviewedAt)}</span>
						{#if projectName(review)}<span class="pj">{projectName(review)}</span>{/if}
					</span>
				</button>
			{/each}
		{/if}
	</aside>

	{#if treeView}
		{@const t = treeSummary}
		{@const lead = treeRows[0].item}
		<section class="card" aria-label="Tree review card">
			<div class="card-scroll">
				<h2 class="h1"><span class="title">{titleOf(lead)}</span> <span class="tree-chip">Tree · {plural(t.reviews.length, 'session')}</span></h2>
				<div class="meta">
					{#if projectName(lead)}<span>{projectName(lead)}</span>{/if}
					{#if t.folders > 1}<span>{t.folders} folders</span>{/if}
					{#if t.from}<span>{clock(t.from)} – {clock(t.to)}</span>{/if}
					{#if t.cost !== null}<span>${t.cost.toFixed(2)} together</span>{/if}
				</div>
				<div class="verdict-row">
					<div class={`verdict ${t.flagged > 0 ? 'check' : 'clear'}`}>
						<span class="k">{verdictLabel(t.flagged > 0 ? 'check' : 'clear')}</span>
						<span class="v">{t.flagged > 0
							? `${t.flagged} of ${plural(t.reviews.length, 'session')} ${t.flagged === 1 ? 'has' : 'have'} flags (${t.flags} in all). Open a session to see them.`
							: `No flag in any of the ${t.reviews.length} sessions. No flag is not a pass: open each to check its last test run.`}</span>
					</div>
				</div>

				<div class="sec">
					<div class="sh">Sessions in this tree <i>click one for its own card</i></div>
					{#each treeRows as row, i (row.item.sessionKey)}
						{@const m = row.item}
						<button type="button" class="member" data-review-key={m.sessionKey} onclick={() => { const back = treeRoot; select(m); treeReturn = back; }} title="Its own card (Esc comes back here)">
							<TreeRails depth={row.depth} last={row.last} rails={row.rails} base={30} step={20} reach={10} mid={18} gap={5} opens={(treeRows[i + 1]?.depth ?? 0) > 0 ? 28 : false} inferred={!!m.tree?.inferred && row.depth > 0} />
							<span class="indent" style:width="{row.depth * 20}px" aria-hidden="true"></span>
							<span class="ti">{titleOf(m)}</span>
							<span class="how">{m.tree?.parent && row.depth > 0 ? (m.tree.inferred ? 'inferred' : (m.tree.relation ?? 'linked')) : 'root'}{#if projectName(m)}{' · '}{projectName(m)}{/if}{#if m.gitBranch && worktreeLabel(projectName(m), m.gitBranch) !== null}{' · '}{m.gitBranch}{/if}</span>
							<ProviderBadge provider={m.provider} compact />
							<span class="state">
								{#if m.flags.length > 0}<span class="bad">▲ {m.flags[0].title}{#if m.flags.length > 1} +{m.flags.length - 1}{/if}</span>
								{:else if m.reviewedAt}<span>✓ reviewed {clock(m.reviewedAt)}</span>
								{:else if m.verdict.level === 'passed'}<span class="ok">✓ {passedWhat(m)} passed</span>
								{:else}<span>no flags</span>{/if}
							</span>
						</button>
					{/each}
				</div>

				<div class="sec">
					<div class="sh">Edited across the tree <i>{plural(t.files.length, 'file')}{#if t.added || t.removed}{' · '}<span class="add">+{t.added}</span> <span class="del">−{t.removed}</span>{/if}</i></div>
					{#if t.files.length === 0}<div class="row empty"><span class="p">No file edited with the agents' edit tools.</span></div>{/if}
					{#each t.files.slice(0, 20) as { file, review } (review.sessionKey + file.path)}
						{@const n = lines(file.added, file.removed)}
						<div class="row tree-file">
							<span class="p" title={file.path}>{file.displayPath}</span>
							<span class="who">{projectName(review)}</span>
							{#if n}<span class="n"><span class="add">{n.added}</span> <span class="del">{n.removed}</span></span>{:else}<span class="n"></span>{/if}
						</div>
					{/each}
					{#if t.files.length > 20}<div class="row empty"><span class="p">{t.files.length - 20} more in the sessions' own cards</span></div>{/if}
				</div>
			</div>

			<div class="act">
				<button type="button" class="btn pri" onclick={markTree} disabled={marking || t.open.length === 0} title="Mark every session of the tree reviewed (m)">{t.open.length === 0 ? 'All reviewed' : `Mark ${plural(t.open.length, 'session')} reviewed`}</button>
				<span class="keys">↑↓ select · m mark the tree</span>
				<button type="button" class="btn" onclick={() => copyTreeCommand(lead)} title={`Copy: c9watch review ${lead.sessionKey} --tree`}>{copied ? 'Copied' : 'Copy CLI'}</button>
			</div>
			{#if actionError}<div class="action-error" role="alert">{actionError}</div>{/if}
		</section>
	{:else if selected && timelineOpen}
		{@const flag = flagIndex !== null ? selected.flags[flagIndex] : null}
		<section class="timeline" aria-label="Timeline">
			<header class="timeline-head">
				<button type="button" class="btn" onclick={() => closeTimeline(true)} title={changesReturn ? 'Back to Changes (Esc)' : 'Back to the card (Esc)'}>{changesReturn ? '← Changes' : '← Review card'}</button>
				<span class="timeline-title">{titleOf(selected)}</span>
				<ProviderBadge provider={selected.provider} compact />
				<span class="keys">j k step · ] [ flags · m mark · Esc back</span>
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
						<SessionTimelineList bind:this={timelineList} events={timelineEvents} {focusId} {marked} onInspect={inspect} />
					{/if}
				</div>
				<div class="timeline-inspector">
					{#if inspected?.callId}
						<div class="change">
							<div class="sh">Change
								{#if inspected.category === 'file'}<button type="button" class="link" onclick={() => openChanges({ seq: Number(inspected?.id.replace('activity-', '')) })}>see it in Changes</button>{/if}
							</div>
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
	{:else if selected && changesOpen}
		<ChangesView
			bind:this={changesView}
			review={selected}
			{activity}
			{conversation}
			initialPath={changesPath}
			initialSeq={changesSeq}
			initialScope={changesScope}
			pid={liveSession?.pid ?? null}
			onBack={() => closeChanges(true)}
			onTimeline={(seq) => openTimeline(seq, { fromChanges: true })}
		/>
	{:else if selected}
		{@const r = selected}
		{@const last = lastRunText(r)}
		<section class="card" aria-label="Review card">
			<div class="card-scroll" bind:this={cardScroll}>
				<h2 class="h1"><span class="title">{titleOf(r)}</span> <ProviderBadge provider={r.provider} compact />{#if liveSession}<span class="live" title="The session is still open">LIVE</span>{/if}</h2>
				{#if liveTitle && r.title && liveTitle !== r.title}<div class="also-title">First prompt: {r.title}</div>{/if}
				{#if r.tree && everything.filter((x) => x.tree?.root === r.tree?.root).length > 1}
					{@const treeLead = everything.find((x) => x.sessionKey === r.tree?.root) ?? everything.find((x) => x.tree?.root === r.tree?.root)}
					{@const treeCount = everything.filter((x) => x.tree?.root === r.tree?.root).length}
					<button type="button" class="tree-back" onclick={() => treeLead && openTree(r.tree!.root, treeLead)} title={treeReturn ? 'Show the whole tree (Esc)' : 'Show the whole tree'}>{#if r.sessionKey === r.tree.root}↑ Leads a tree of {treeCount} · show the tree{:else}↑ Part of the tree of {treeLead ? titleOf(treeLead) : r.tree.root}{#if r.tree.relation && r.tree.parent}{' · '}{r.tree.inferred ? 'inferred' : r.tree.relation}{/if}{/if}</button>
				{/if}
				<div class="meta">
					{#if r.projectPath}<span>{homePath(r.projectPath)}</span>{/if}
					{#if r.gitBranch}<span>branch {r.gitBranch}</span>{/if}
					{#if r.startedAt}<span>{clock(r.startedAt)} – {clock(r.endedAt)}</span>{/if}
					<span>{endedText(r, liveSession !== null)}</span>
				</div>

				<div class="verdict-row">
					<div class={`verdict ${r.verdict.level}`}>
						<span class="k">{verdictLabel(r.verdict.level, passedWhat(r))}</span>
						<span class="v">{#each verdictParts(r.verdict.text) as part}{#if part.code}<code>{part.text}</code>{:else}{part.text}{/if}{/each}</span>
					</div>
					<div class={`lastrun ${last.tone}`} title={[last.run?.command, last.run?.resultLine, bySubagent(last.run)].filter(Boolean).join('\n') || undefined}>
						<span class="k">{last.label}</span>
						<span class="v">{last.text}{#if last.run}{' '}<small>{clock(last.run.timestamp)}</small>{/if}</span>
						{#if last.run?.resultLine}<span class="said">{last.run.resultLine}</span>{/if}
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
								<span class="go chevron-mark closed" aria-hidden="true"><Icon name="chevron" /></span>
							</button>
						{/each}
					</div>
				{/if}

				{#if r.notes && r.notes.length > 0}
					<div class="sec">
						<div class="sh">Notes <i>ordinary work, good to know; not counted as flags</i></div>
						{#each noteGroups(r.notes) as group (group.key)}
							{@const many = group.notes.length > 1}
							{@const open = many && openNotes.includes(group.key)}
							<button
								type="button"
								class="row link note"
								aria-expanded={many ? open : undefined}
								title={many ? 'List them' : 'Open the timeline at this moment'}
								onclick={() => (many ? toggleNotes(group.key) : showNote(group.notes[0]))}
							>
								<span class="p"><span class="what">{group.title}</span>{#if !open}{listMore(group.about)}{/if}</span>
								<span class="x">{#if many}<span class="chevron-mark" class:closed={!open} aria-hidden="true"><Icon name="chevron" /></span>{:else}{@render by(group.notes[0])}{clock(group.notes[0].timestamp)}{/if}</span>
							</button>
							{#if open}
								{#each group.notes as note, index (note.seq + '-' + index)}
									{@const n = lines(note.added, note.removed)}
									<button type="button" class="row link note one" title="Open the timeline at this moment" onclick={() => showNote(note)}>
										<span class="p">{listMore(aboutOf(note), 3)}</span>
										<span class="x">{@render by(note)}{#if n}<span class="add">{n.added}</span> <span class="del">{n.removed}</span>{' · '}{/if}{clock(note.timestamp)}</span>
									</button>
								{/each}
							{/if}
						{/each}
					</div>
				{/if}

				<div class="sec cols">
					<div>
						<div class="sh">Edited by the agent <i>{plural(r.files.count, 'file')}{#if r.files.added !== undefined}{' · '}<span class="add">+{r.files.added}</span> <span class="del">−{r.files.removed ?? 0}</span>{/if}</i></div>
						{#if r.files.items.length === 0}<div class="row empty"><span class="p">No file edited with the agent's edit tools.</span></div>{/if}
						{#each filesOpen ? r.files.items : r.files.items.slice(0, SECTION_ROWS) as file (file.path)}
							{@const n = lines(file.added, file.removed)}
							<button type="button" class="row link" title={[file.path, bySubagent(file), 'See its diff in Changes'].filter(Boolean).join('\n')} onclick={() => showFile(file)}>
								<span class="p">{file.displayPath}</span>
								<span>
									{@render by(file)}{#if file.deleted}<span class="del">deleted</span>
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
							<div class="sh sub">Also changed <i>not with the edit tools: commands, installs, you</i></div>
							{#each r.files.unrecorded.slice(0, filesOpen ? undefined : SECTION_ROWS) as file (file.displayPath)}
								<button type="button" class="row link" title={`git status ${file.status}, changed ${clock(file.modifiedAt)}\nSee its diff`} onclick={() => openChanges({ path: file.displayPath })}>
									<span class="p out">{file.displayPath}</span>
									<span class="x">{file.status} · {clock(file.modifiedAt)}</span>
								</button>
							{/each}
						{/if}
					</div>
					<div>
						<div class="sh">Ran <i>{plural(r.commands.count, 'command')}{#if r.commands.failed > 0}{' · '}<span class="bad">{r.commands.failed} failed</span>{/if}</i></div>
						{#if r.commands.items.length === 0}<div class="row empty"><span class="p">No command run.</span></div>{/if}
						{#each commandsOpen ? r.commands.items : r.commands.items.slice(-SECTION_ROWS) as command, index (`${command.seq}-${index}`)}
							<button
								type="button"
								class="row link"
								class:dim={command.laterPassed}
								title={[command.danger && `▲ ${command.danger.title}`, command.command, commandNote(command, true), command.resultLine, bySubagent(command), command.subagent ? 'Open the timeline at the subagent' : 'Open the timeline at this command'].filter(Boolean).join('\n')}
								onclick={() => showCommand(command)}
							>
								<span class="p" class:bad={commandTone(command) === 'bad'} class:fl={commandTone(command) === 'warn'}>{#if command.danger}<span class="dm" aria-label={command.danger.title}>▲</span>{/if}{command.command ?? '(command text not recorded)'}</span>
								<span class="x">{@render by(command)}{commandNote(command)} · {clock(command.timestamp)}</span>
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
				<button type="button" class="btn" onclick={() => openChanges()} title="What the session changed, file by file (c)">Changes</button>
				<button type="button" class="btn" onclick={() => (r.flags.length > 0 ? showFlag(0) : openTimeline())} title="Open the timeline (Enter)">Open timeline</button>
				{#if canJump}
					<button type="button" class="btn" onclick={jumpOrOpenFolder} title="Bring the session’s terminal or app to the front">Jump to session</button>
				{:else if r.projectPath}
					<button type="button" class="btn" onclick={jumpOrOpenFolder} title={`Open ${homePath(r.projectPath)}`}>Open project folder</button>
				{/if}
				<span class="keys">↑↓ select · c changes · ⏎ timeline · m mark</span>
				<button type="button" class="btn" onclick={copyCommand} title={`Copy: c9watch review ${r.sessionKey}`}>{copied ? 'Copied' : 'Copy CLI'}</button>
			</div>
			{#if actionError}<div class="action-error" role="alert">{actionError}</div>{/if}
		</section>
	{:else if $reviewQueue && !$reviewError}
		<section class="card empty-card">
			<div class="done">
				{#if allToReview.length === 0 && reviewed.length > 0}
					<div class="done-t">All caught up</div>
					<p>{plural(reviewed.length, 'session')} reviewed in the last {REVIEW_WINDOW_HOURS} hours. New ones show up here when they end.</p>
				{:else if onlyFlagged && allToReview.length > 0}
					<div class="done-t">No flagged session</div>
					<p>{plural(allToReview.length, 'session')} to review had no flag. Turn off “only flagged” to see them.</p>
				{:else}
					<div class="done-t">Nothing to review</div>
				{/if}
			</div>
		</section>
	{:else}
		<section class="card empty-card"></section>
	{/if}
	{#if undo}
		<div class="undo" role="status">
			<span>{undo.text}</span>
			<button type="button" class="btn" onclick={undoMark} title="Undo (z)">Undo</button>
		</div>
	{/if}
</div>

<style>
	.review {
		flex: 1;
		min-height: 0;
		display: grid;
		grid-template-columns: 340px minmax(0, 1fr);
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
		align-items: center;
	}
	.reviewed-head { margin-top: 14px; }
	.window { font-style: normal; letter-spacing: 0.04em; text-transform: none; margin-left: 6px; color: var(--text-muted); }
	.refresh-btn {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		height: 26px;
		font: 11px var(--font-mono);
		letter-spacing: 0.04em;
		color: var(--text-secondary);
		background: none;
		border: 1px solid var(--border-default);
		padding: 0 10px;
		cursor: pointer;
		text-transform: none;
	}
	.refresh-btn:hover:not(:disabled) { color: var(--text-primary); border-color: var(--text-primary); }
	.store-error { font-size: 12px; border-bottom: 1px solid var(--border-muted); }
	.confirm { margin: 0 20px 10px; padding: 10px 12px; border: 1px solid var(--border-default); background: var(--bg-elevated); font-size: 12px; }
	.confirm ul { margin: 6px 0 10px; padding-left: 18px; color: var(--text-secondary); max-height: 140px; overflow-y: auto; }
	.confirm-act { display: flex; gap: 8px; }
	.live { font: 10px var(--font-mono); letter-spacing: 0.08em; color: var(--accent-green); border: 1px solid rgba(0, 255, 136, 0.4); padding: 2px 6px; }
	.also-title { margin-top: 4px; font-size: 12px; color: var(--text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.link { font: 11px var(--font-mono); background: none; border: 0; color: var(--text-secondary); text-decoration: underline; text-underline-offset: 3px; cursor: pointer; text-transform: none; letter-spacing: 0; margin-left: auto; }
	.link:hover { color: var(--text-primary); }
	.done { margin: auto; text-align: center; color: var(--text-secondary); max-width: 360px; padding: 40px 20px; }
	.done-t { font: 600 13px var(--font-mono); letter-spacing: 0.1em; text-transform: uppercase; color: var(--text-primary); margin-bottom: 8px; }
	.empty-card { align-items: center; justify-content: center; }
	.review { position: relative; }
	.undo {
		position: absolute;
		left: 50%;
		bottom: 72px;
		transform: translateX(-50%);
		display: flex;
		align-items: center;
		gap: 14px;
		padding: 8px 10px 8px 16px;
		background: var(--bg-card);
		border: 1px solid var(--border-default);
		box-shadow: 0 6px 24px rgba(0, 0, 0, 0.5);
		font: 12px var(--font-mono);
		z-index: 5;
		max-width: calc(100% - 40px);
	}
	.undo span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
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
	.item.sel.tree-open .tree-chip { color: var(--text-primary); border-color: var(--text-primary); }
	.item { position: relative; }
	.item.kid { padding: 8px 20px 8px calc(20px + var(--depth, 1) * 16px); }
	.item.kid .ti { font-size: 13px; color: var(--text-description); }
	.tree-chip {
		flex: none;
		font-family: var(--font-mono);
		font-size: 10px;
		letter-spacing: 0.04em;
		color: var(--text-description);
		border: 1px solid var(--border-default);
		padding: 1px 6px;
		white-space: nowrap;
	}
	h2 .tree-chip { font-size: 12px; vertical-align: 3px; }
	.member {
		position: relative;
		display: grid;
		grid-template-columns: auto minmax(0, max-content) minmax(0, 1fr) auto auto;
		align-items: center;
		gap: 10px;
		width: 100%;
		text-align: left;
		font: inherit;
		color: inherit;
		background: var(--bg-card);
		border: 1px solid var(--border-muted);
		padding: 9px 14px;
		margin-bottom: 4px;
		cursor: pointer;
	}
	.member:hover { border-color: var(--border-default); }
	.member .ti { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.member .how, .member .state { font-family: var(--font-mono); font-size: 11px; color: var(--text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.member .state { max-width: 360px; text-align: right; }
	.row.tree-file { grid-template-columns: minmax(0, 1fr) 140px 90px; }
	.row.tree-file .who { color: var(--text-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
	.row.tree-file .n { text-align: right; }
	.tree-back {
		display: block;
		margin: 2px 0 8px;
		padding: 0;
		background: none;
		border: 0;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-secondary);
		cursor: pointer;
	}
	.tree-back:hover { color: var(--text-primary); text-decoration: underline; text-underline-offset: 3px; }
	.item.done { opacity: 0.6; }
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
	.verdict.check { border-color: var(--accent-amber); background: rgba(var(--accent-amber-rgb), 0.06); }
	.verdict.look { border-color: rgba(var(--accent-amber-rgb), 0.45); }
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
	.verdict .v code { font-family: var(--font-mono); font-size: 0.92em; overflow-wrap: anywhere; }
	.lastrun { display: flex; flex-direction: column; gap: 4px; min-width: 170px; }
	.lastrun .k { color: var(--text-muted); }
	.lastrun .v { font-family: var(--font-mono); font-size: 13px; white-space: nowrap; }
	.lastrun.bad { border-color: rgba(255, 60, 60, 0.5); }
	.lastrun.bad .v { color: var(--accent-red); }
	.lastrun.warn .v { color: var(--accent-amber); }
	.lastrun.ok .v { color: var(--accent-green); }
	.lastrun.none .v { color: var(--text-muted); }
	.lastrun small { color: var(--text-muted); font-size: 11px; }
	.said { color: var(--text-muted); }
	.lastrun .said { max-width: 320px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font: 11px/1.4 var(--font-mono); }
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
	.dm { margin-right: 6px; }
	.mine { margin-left: 6px; }
	.chip {
		padding: 0 4px;
		border: 1px solid var(--border-default);
		color: var(--text-secondary);
		font-size: 10.5px;
		letter-spacing: 0.04em;
	}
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
	.go { align-self: center; }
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
	/* .link underlines text buttons; a file or command row is a list row. */
	.row.link { margin-left: 0; text-decoration: none; cursor: pointer; transition: background-color var(--transition-fast); }
	.row.link:hover { background: var(--bg-elevated); }
	.row.link:hover .p { color: var(--text-primary); }
	.row.dim { opacity: 0.55; }
	.row .p { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.row.empty .p { color: var(--text-muted); }
	.row .x { color: var(--text-muted); white-space: nowrap; }
	.row .chip { margin-right: 8px; }
	.note { align-items: baseline; }
	.note .what { margin-right: 12px; font: 13px/1.5 var(--font-sans); }
	.note.one { padding-left: 16px; }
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
		background: var(--bg-base);
	}
	/* Gives way first when the row is too narrow for the buttons. */
	.keys { margin-left: auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; font-family: var(--font-mono); font-size: 11px; color: var(--text-muted); white-space: nowrap; }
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
	.timeline-head .keys { margin-left: auto; }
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
		.note .p { white-space: normal; overflow-wrap: anywhere; }
		.cols { grid-template-columns: 1fr; gap: 12px; }
		/* The change and the call stay: below the list, not hidden. */
		.timeline-body { grid-template-columns: 1fr; grid-template-rows: minmax(0, 1fr) minmax(0, 45%); }
		.timeline-inspector { border-left: 0; border-top: 1px solid var(--border-muted); }
		.undo { bottom: 96px; }
	}
</style>
