<script lang="ts">
	import Icon from '$lib/components/ui/Icon.svelte';
	import { fade } from '$lib/transitions';
	import { projectKey, projectLabel } from '$lib/project-group';
	import { fadeIn, flyIn, listFlip } from '$lib/transitions';
	import { onMount, untrack } from 'svelte';
	import { browser } from '$app/environment';
	import {
		sortedSessions,
		attentionInbox,
		expandedSessionId,
		currentConversation,
		visibleTopLevelSessionIds,
		sessionsLoaded,
		showInAppNotification
	} from '$lib/stores/sessions';
	import { getConversation, stopSession, openSession, getDetectionDiagnostics, CapabilityDisabledError } from '$lib/api';
	import { toolsLoadedFor, withConversationLoader } from '$lib/stores/conversation-loader';
	import { get } from 'svelte/store';
	import { isDemoMode, toggleDemoMode } from '$lib/demo';
	import { isTauri, wsClient } from '$lib/ws';
	import StatusBar from '$lib/components/StatusBar.svelte';
	import ScanningState from '$lib/components/ScanningState.svelte';
	import SessionCard from '$lib/components/SessionCard.svelte';
	import DenseBoard from '$lib/components/DenseBoard.svelte';
	import SessionTree from '$lib/components/SessionTree.svelte';
	import {
		chooseMonitorSort,
		loadMonitorSort,
		monitorSortOptions,
		shownMonitorSort,
		type MonitorSortState
	} from '$lib/monitor-sort';
	import Select from '$lib/components/ui/Select.svelte';
	import ExpandedCardOverlay from '$lib/components/ExpandedCardOverlay.svelte';
	import ReportedSessionOverlay from '$lib/components/ReportedSessionOverlay.svelte';
	import ToastNotifications from '$lib/components/ToastNotifications.svelte';
	import QRCodeModal from '$lib/components/QRCodeModal.svelte';
	import ConnectionScreen from '$lib/components/ConnectionScreen.svelte';
	import type { Session } from '$lib/types';
	import { SessionStatus } from '$lib/types';
	import { countStatusBuckets, monitorBuckets, sessionBucket, type StatusBucket } from '$lib/status-utils';
	import { isStatusUncertain } from '$lib/harness-utils';
	import SessionHistory from '$lib/components/SessionHistory.svelte';
	import CostTracker from '$lib/components/CostTracker.svelte';
	import { refreshCostData } from '$lib/stores/cost';
	import { initAwayTracking, markPidSeen } from '$lib/stores/away';
	import { refreshSessionHistory } from '$lib/stores/history';
	import ReviewTab from '$lib/components/ReviewTab.svelte';
	import { reviewQueue, refreshReviewQueue, resetReviewQueue, reviewRequest } from '$lib/stores/review';
	import MemoryViewer from '$lib/components/MemoryViewer.svelte';
	import SettingsTab from '$lib/components/SettingsTab.svelte';
	import { observedWorkingSince } from '$lib/stores/monitor-clock';
	import SubscriptionUsage from '$lib/components/SubscriptionUsage.svelte';
	import FdaBanner from '$lib/components/FdaBanner.svelte';
	import HiddenSessionsNotice from '$lib/components/HiddenSessionsNotice.svelte';
	import StaleSessionsNotice from '$lib/components/StaleSessionsNotice.svelte';
	import HarnessNotice from '$lib/components/HarnessNotice.svelte';
	import { harnessDoctor, loadHarnessDoctor } from '$lib/stores/harness';
	import UpdateBanner from '$lib/components/UpdateBanner.svelte';
	import DebugConsole from '$lib/components/DebugConsole.svelte';
	import type { HiddenClaudeSession, SessionProvider, UnreadableSource } from '$lib/types';
	import ProviderFilter from '$lib/components/ProviderFilter.svelte';
	import { providerFilter } from '$lib/stores/provider-filter';
	import { PROVIDERS, isHiddenInternalSession, matchesProvider, providerFilterLabel, providerSessionKey, providerOf, sessionKeyOf } from '$lib/provider';

	// Keep observing when the Monitor tab or duration fields are hidden.
	onMount(() => observedWorkingSince.subscribe(() => {}));

	let demoActive = $derived($isDemoMode);
	let showQRModal = $state(false);

	let needsConnection = $state(!isTauri());

	// The desktop forgot this device (or restarted): back to pairing.
	onMount(() => {
		if (isTauri()) return;
		const onAuthRequired = () => (needsConnection = true);
		wsClient.on('authRequired', onAuthRequired);
		return () => wsClient.off('authRequired', onAuthRequired);
	});

	let sessions = $derived($sortedSessions);
	let activeSessionIds = $derived(new Set(sessions.map((s) => sessionKeyOf(s))));
	let attentionItems = $derived(
		$attentionInbox.filter((item) => matchesProvider(item.session, $providerFilter))
	);
	let attentionReturnTitle = $derived.by(() => {
		const native = attentionItems.filter((item) => item.returnKind === 'native').length;
		const project = attentionItems.filter((item) => item.returnKind === 'project').length;
		const application = attentionItems.filter((item) => item.returnKind === 'application').length;
		const conversation = attentionItems.length - native - project - application;
		return `High-confidence attention items — ${native} exact terminal, ${project} project only (select terminal manually), ${application} application only, ${conversation} exact conversation`;
	});
	let expandedId = $derived($expandedSessionId);
	let conversation = $derived($currentConversation);

	let viewMode = $state<'project' | 'all' | 'dense'>('project');
	// 'tree' is an opt-in view offered in the sort menu (roadmap M12): it
	// shows every live session and subagent under the session that started
	// it. The list sort is kept while the tree is shown ($lib/monitor-sort).
	let sortState = $state<MonitorSortState>({ listSort: 'attention', tree: false });
	let sortMode = $derived(shownMonitorSort(sortState));
	let isTree = $derived(sortState.tree);
	let isDense = $derived(viewMode === 'dense' && !isTree);
	const sortOptions = monitorSortOptions(isTauri());
	/** Picking a view button leaves the tree view, back to the list sort. */
	function setViewMode(mode: typeof viewMode) {
		viewMode = mode;
		sortState = { ...sortState, tree: false };
	}

	let isCompact = $state(false);

	// Dense view text size, stepped by the A−/A+ buttons.
	const DENSE_FONT_SCALES = [0.9, 1, 1.1, 1.2, 1.35, 1.5];
	let denseFontScale = $state(1);
	let denseFontStep = $derived(DENSE_FONT_SCALES.indexOf(denseFontScale));
	function stepDenseFont(delta: number) {
		const next = DENSE_FONT_SCALES[denseFontStep + delta];
		if (next !== undefined) denseFontScale = next;
	}

	let activeTab = $state<'monitor' | 'review' | 'history' | 'cost' | 'memory' | 'settings'>('monitor');
	// Counts what the REVIEW list shows: the provider filter applies.
	let reviewCount = $derived(($reviewQueue?.toReview ?? []).filter((review) => matchesProvider(review, $providerFilter)).length);

	// The REVIEW tab's count and the ▲ marks: read the queue now, every
	// minute while the tab is open (every few minutes otherwise), when the
	// window gets focus, and afresh when demo mode swaps the data source.
	const REVIEW_REFRESH_MS = 5 * 60 * 1000;
	const REVIEW_REFRESH_OPEN_MS = 60 * 1000;
	let reviewSource: boolean | null = null;
	$effect(() => {
		const demo = demoActive;
		if (reviewSource !== null && reviewSource !== demo) void resetReviewQueue();
		else void refreshReviewQueue();
		reviewSource = demo;
	});
	$effect(() => {
		const every = activeTab === 'review' ? REVIEW_REFRESH_OPEN_MS : REVIEW_REFRESH_MS;
		const timer = setInterval(() => void refreshReviewQueue(), every);
		const onFocus = () => void refreshReviewQueue();
		window.addEventListener('focus', onFocus);
		return () => {
			clearInterval(timer);
			window.removeEventListener('focus', onFocus);
		};
	});
	// A ▲ on a Monitor card or History row opens that session's card.
	$effect(() => {
		if ($reviewRequest) activeTab = 'review';
	});
	let fdaLikelyNeeded = $state(false);
	let hiddenClaudeSessions = $state<HiddenClaudeSession[]>([]);
	let sessionsStale = $state(false);
	let staleProviders = $state<SessionProvider[]>([]);
	let unreadableSources = $state<UnreadableSource[]>([]);
	let showDebugConsole = $state(false);
	let showRenameHint = $state(false);

	// Detect macOS native fullscreen to switch tab-bar padding.
	// CSS `display-mode: fullscreen` does NOT fire for native macOS fullscreen.
	// We use Tauri's window resize event + a short delay so isFullscreen()
	// is queried after the transition has settled (avoids stale values).
	let isFullscreen = $state(false);

	// "While you were away" summary on waiting cards.
	onMount(() => initAwayTracking());

	onMount(() => {
		if (browser) {
			const saved = localStorage.getItem('sessionViewMode');
			if (saved === 'project' || saved === 'all' || saved === 'dense') {
				viewMode = saved;
			}
			sortState = loadMonitorSort(
				localStorage.getItem('monitorSort'),
				localStorage.getItem('monitorSortBeforeTree'),
				isTauri()
			);
			const savedCompact = localStorage.getItem('sessionViewCompact');
			if (savedCompact === 'true') {
				isCompact = true;
			}
			const savedFontScale = Number(localStorage.getItem('denseFontScale'));
			if (DENSE_FONT_SCALES.includes(savedFontScale)) {
				denseFontScale = savedFontScale;
			}
		}

		refreshCostData();
		refreshSessionHistory();
		loadHarnessDoctor();

		if (!isTauri()) return;

		let unlisten: (() => void) | null = null;
		let timer: ReturnType<typeof setTimeout> | null = null;

		(async () => {
			const { getCurrentWindow } = await import('$lib/data/platform');
			const win = getCurrentWindow();

			// Check once on mount
			isFullscreen = await win.isFullscreen();

			// Re-check after every resize with a delay so the transition settles
			unlisten = await win.onResized(async () => {
				if (timer) clearTimeout(timer);
				timer = setTimeout(async () => {
					isFullscreen = await win.isFullscreen();
				}, 150);
			});
		})();

		// Live detection diagnostics (FDA banner)
		let stopDiagnostics: (() => void) | null = null;
		let disposed = false;
		import('$lib/data/live')
			.then(({ watchDiagnostics }) =>
				watchDiagnostics((diag) => {
					fdaLikelyNeeded = diag.fdaLikelyNeeded;
					if (!get(isDemoMode)) {
						// A live update is newer than any one-off read still
						// in flight: drop that read so it can't bring back an
						// old stale mark (or hide a current one). Demo mode
						// keeps its read: the demo data comes from it.
						diagnosticsRequest++;
						hiddenClaudeSessions = diag.hiddenClaudeSessions ?? [];
						sessionsStale = diag.sessionsStale ?? false;
						staleProviders = diag.staleProviders ?? [];
						unreadableSources = diag.unreadableSources ?? [];
					}
				})
			)
			.then((stop) => {
				if (disposed) stop();
				else stopDiagnostics = stop;
			});

		return () => {
			disposed = true;
			stopDiagnostics?.();
			unlisten?.();
			if (timer) clearTimeout(timer);
		};
	});

	// Diagnostics for the hidden-sessions notice: real ones, or demo data.
	// Only the newest request may write, so a slow answer from before a demo
	// toggle can't overwrite the current one.
	let diagnosticsRequest = 0;
	$effect(() => {
		if (!browser) return;
		void demoActive;
		const request = ++diagnosticsRequest;
		const apply = (hidden: HiddenClaudeSession[], stale: boolean, providers: SessionProvider[], unreadable: UnreadableSource[] = []) => {
			if (request !== diagnosticsRequest) return;
			hiddenClaudeSessions = hidden;
			sessionsStale = stale;
			staleProviders = providers;
			unreadableSources = unreadable;
		};
		getDetectionDiagnostics()
			.then((d) => apply(d?.hiddenClaudeSessions ?? [], d?.sessionsStale ?? false, d?.staleProviders ?? [], d?.unreadableSources ?? []))
			.catch(() => apply([], false, []));
	});

	$effect(() => {
		if (browser) {
			localStorage.setItem('sessionViewCompact', String(isCompact));
		}
	});

	$effect(() => {
		if (browser) {
			localStorage.setItem('denseFontScale', String(denseFontScale));
		}
	});

	$effect(() => {
		if (browser) {
			localStorage.setItem('sessionViewMode', viewMode);
		}
	});

	$effect(() => {
		if (browser) {
			localStorage.setItem('monitorSort', sortMode);
			localStorage.setItem('monitorSortBeforeTree', sortState.listSort);
		}
	});

	$effect(() => {
		if (!browser) return;

		const tabByKey: Record<string, typeof activeTab> = {
			'1': 'monitor',
			'2': 'review',
			'3': 'history',
			'4': 'cost',
			'5': 'memory',
			'6': 'settings'
		};

		const handler = (e: KeyboardEvent) => {
			if (!(e.metaKey || e.ctrlKey)) return;
			if (e.altKey || e.shiftKey) return;
			const tab = tabByKey[e.key];
			if (!tab) return;

			const target = e.target as HTMLElement | null;
			if (target) {
				const tag = target.tagName;
				if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
				if (target.isContentEditable) return;
			}

			e.preventDefault();
			activeTab = tab;
		};

		window.addEventListener('keydown', handler);
		return () => window.removeEventListener('keydown', handler);
	});

	type ProjectGroup = Record<StatusBucket, Session[]> & {
		path: string;
		displayName: string;
		lastModified: number;
	};

	function projectName(path: string): string {
		return projectLabel(path);
	}

	function byLastActive(a: Session, b: Session): number {
		return (Date.parse(b.modified) || 0) - (Date.parse(a.modified) || 0);
	}

	function byProject(a: Session, b: Session): number {
		return projectName(projectKey(a)).localeCompare(projectName(projectKey(b))) ||
			projectKey(a).localeCompare(projectKey(b));
	}

	// Group sessions by project (the git repository, so its worktrees
	// share one group; a folder outside a repository is its own), then by status
	function groupByProjectAndStatus(sessions: Session[]) {
		const groups: ProjectGroup[] = [];

		sessions.forEach(session => {
			const key = projectKey(session);
			let group = groups.find(g => g.path === key);
			if (!group) {
				group = {
					path: key,
					displayName: projectName(key),
					attention: [],
					idle: [],
					working: [],
					unknown: [],
					lastModified: 0
				};
				groups.push(group);
			}

			addToGroup(group, session);
		});

		if (sortMode === 'last-active') {
			for (const group of groups) {
				for (const { id } of monitorBuckets(true)) group[id].sort(byLastActive);
			}
			return groups.sort((a, b) => b.lastModified - a.lastModified);
		}
		if (sortMode === 'project') {
			return groups.sort((a, b) => a.displayName.localeCompare(b.displayName) ||
				a.path.localeCompare(b.path));
		}

		return sortGroups(groups);
	}

	function groupSessionsByStatus(sessions: Session[]) {
		const groups: Record<StatusBucket, Session[]> = { attention: [], idle: [], working: [], unknown: [] };

		sessions.forEach(session => {
			const bucket = sessionBucket(session);
			if (bucket) groups[bucket].push(session);
		});

		const oldestFirst = (a: Session, b: Session) => Date.parse(a.modified) - Date.parse(b.modified);
		const sortSessions = sortMode === 'project' ? byProject :
			sortMode === 'last-active' ? byLastActive : oldestFirst;

		return monitorBuckets(groups.unknown.length > 0).map(({ id, label }) => ({
			id,
			label,
			sessions: groups[id].sort(sortSessions),
			type: id
		})).filter(g => g.sessions.length > 0);
	}

	function addToGroup(group: ProjectGroup, session: Session) {
		const modified = new Date(session.modified).getTime();
		if (modified > group.lastModified) {
			group.lastModified = modified;
		}

		const bucket = sessionBucket(session);
		if (bucket) group[bucket].push(session);
	}

	/** Count of a project's sessions in the buckets shown before `bucketIndex`. */
	function bucketStart(group: ProjectGroup, bucketIndex: number): number {
		let count = 0;
		for (const { id } of buckets.slice(0, bucketIndex)) count += group[id].length;
		return count;
	}

	function sortGroups(groups: ProjectGroup[]) {
		// Sort groups: priority to those needing attention, then by modification time
		return groups.sort((a, b) => {
			const aNeedsAttention = a.attention.length > 0;
			const bNeedsAttention = b.attention.length > 0;
			if (aNeedsAttention !== bNeedsAttention) return aNeedsAttention ? -1 : 1;

			const aNeedsIdle = a.idle.length > 0;
			const bNeedsIdle = b.idle.length > 0;
			if (aNeedsIdle !== bNeedsIdle) return aNeedsIdle ? -1 : 1;

			return b.lastModified - a.lastModified;
		});
	}

	let filteredSessions = $derived(
		sessions
			.filter((session) => $visibleTopLevelSessionIds.has(sessionKeyOf(session)))
			.filter((session) => matchesProvider(session, $providerFilter))
	);

	// The tree view lists child sessions too (the other views nest them in
	// their parent's card), in the attention order of `sessions`.
	let treeSessions = $derived(
		isTree
			? sessions.filter((session) => !isHiddenInternalSession(session) && matchesProvider(session, $providerFilter))
			: []
	);

	let projectGroups = $derived(groupByProjectAndStatus(filteredSessions));
	// Roadmap M2: an Unknown column only while a session's status is uncertain.
	let buckets = $derived(monitorBuckets(filteredSessions.some(isStatusUncertain)));
	let allStatusGroups = $derived(groupSessionsByStatus(filteredSessions));

	// Running-offset arrays so entry animations share a single index namespace
	// per tab (like CostTracker). Each group's starting index is the cumulative
	// count of everything that came before it. Inside a group the header takes
	// `offset + 0` and inner items continue from `offset + 1`.
	let projectOffsets = $derived.by(() => {
		const offsets: number[] = [];
		let acc = 0;
		for (const g of projectGroups) {
			offsets.push(acc);
			acc += 1 + g.attention.length + g.idle.length + g.working.length + g.unknown.length;
		}
		return offsets;
	});
	let allGroupOffsets = $derived.by(() => {
		const offsets: number[] = [];
		let acc = 0;
		for (const g of allStatusGroups) {
			offsets.push(acc);
			acc += 1 + g.sessions.length;
		}
		return offsets;
	});

	let filteredSummary = $derived(countStatusBuckets(filteredSessions));

	let expandedSession = $derived(sessions.find((s) => sessionKeyOf(s) === expandedId) || null);

	$effect(() => {
		if (expandedSession && !matchesProvider(expandedSession, $providerFilter)) {
			expandedSessionId.set(null);
		}
	});

	// Polling replaces session objects; only a provider-qualified selection change
	// should clear/reload the conversation. Read the current object untracked.
	let conversationTarget = $derived(expandedSession ? sessionKeyOf(expandedSession) : null);
	let conversationRequestId = 0;
	let conversationError = $state<string | null>(null);
	/** The desktop does not serve conversations to this remote device. */
	let conversationsOff = $state(false);
	let conversationRetry = $state(0);
	function retryConversation() { conversationRetry += 1; }
	$effect(() => {
		const sessionId = conversationTarget;
		conversationRetry;
		conversationError = null;
		conversationsOff = false;
		const requestId = ++conversationRequestId;
		currentConversation.set(null);
		const selected = untrack(() => expandedSession);
		let cancelled = false;
		let timer: ReturnType<typeof setTimeout>;
		// A reported session has no conversation: its overlay shows the kept status.
		if (sessionId && selected && providerOf(selected) !== 'reported') {
			const selectedKey = sessionKeyOf(selected);
			toolsLoadedFor.set(null);
			async function refresh(initial: boolean) {
				const includeTools = get(toolsLoadedFor) === selectedKey;
				try {
					const task = () => getConversation(selected!.id, selected!.provider, includeTools);
					const conv = await (initial
						? withConversationLoader(selected!.id, selected!.provider, 'conversation', task)
						: task());
					if (cancelled || requestId !== conversationRequestId) return;
					if (includeTools !== (get(toolsLoadedFor) === selectedKey)) return;
					if (providerSessionKey(conv.provider ?? providerOf(selected!), conv.sessionId) !== selectedKey) return;
					conversationError = null;
					currentConversation.set(conv);
				} catch (error) {
					if (error instanceof CapabilityDisabledError) {
						if (!cancelled && requestId === conversationRequestId) conversationsOff = true;
						return;
					}
					if (!cancelled && requestId === conversationRequestId) conversationError = String(error);
					console.error('Failed to fetch conversation:', error);
					// Keep the last successful preview during transient refresh failures.
				} finally {
					// Local providers parse transcripts in full; only OpenCode needs HTTP polling.
					if (providerOf(selected!) === 'opencode' && !cancelled && requestId === conversationRequestId) {
						timer = setTimeout(() => void refresh(false), 2000);
					}
				}
			}
			void refresh(true);
		}
		return () => { cancelled = true; clearTimeout(timer); };
	});

	function handleExpand(session: Session) {
		expandedSessionId.set(sessionKeyOf(session));
	}

	function handleClose() {
		expandedSessionId.set(null);
	}

	function errorText(error: unknown): string {
		return error instanceof Error ? error.message : String(error);
	}

	async function handleStop(session: Session) {
		try {
			await stopSession(session);
		} catch (error) {
			console.error('Failed to stop session:', error);
			// The backend refuses a stop it cannot verify; say why.
			showInAppNotification('Could not stop session', errorText(error));
		}
	}

	async function handleOpen(session: Session) {
		markPidSeen(session.pid);
		try {
			await openSession(session);
		} catch (error) {
			if (error instanceof CapabilityDisabledError) {
				showInAppNotification('Open is off', 'Opening a terminal from remote devices is off. Turn it on in desktop Settings → Remote access.');
				return;
			}
			console.error('Failed to open session:', error);
		}
	}

	/**
	 * Dispatch the newest attention item through its declared return path:
	 * exact terminal focus where supported. Project/application openers
	 * also expand the exact conversation; they do not select an IDE terminal.
	 */
	async function jumpToAttention() {
		const item = attentionItems[0];
		if (!item) return;
		if (item.returnKind === 'native') {
			await handleOpen(item.session);
		} else {
			expandedSessionId.set(item.key);
			if (item.returnKind === 'project' || item.returnKind === 'application') {
				await handleOpen(item.session);
			}
		}
	}

	function handleKeydown(e: KeyboardEvent) {
		const tag = (e.target as HTMLElement)?.tagName;
		if (tag === 'INPUT' || tag === 'TEXTAREA') return;

		// Cmd+Shift+D → debug console (check shift first to avoid triggering demo toggle)
		// On macOS, e.key is lowercase 'd' even with Shift held when Cmd is pressed
		if ((e.key === 'd' || e.key === 'D') && e.shiftKey && (e.metaKey || e.ctrlKey)) {
			e.preventDefault();
			showDebugConsole = !showDebugConsole;
			return;
		}

		if (e.key === 'd' && (e.metaKey || e.ctrlKey)) {
			e.preventDefault();
			toggleDemoMode();
			return;
		}
		if (e.key >= '1' && e.key <= '9' && !expandedId && !e.metaKey && !e.ctrlKey) {
			const index = parseInt(e.key) - 1;
			if (index < filteredSessions.length) {
				handleExpand(filteredSessions[index]);
			}
		}
		if (e.key === 'Tab' && !expandedId) {
			// Find first session needing attention across all projects
			const needsAction = filteredSessions.filter(s =>
				s.status === SessionStatus.NeedsAttention ||
				s.status === SessionStatus.WaitingForInput
			);
			if (needsAction.length > 0) {
				e.preventDefault();
				handleExpand(needsAction[0]);
			}
		}
	}


</script>

<svelte:window on:keydown={handleKeydown} />

{#if needsConnection}
	<ConnectionScreen onconnected={() => (needsConnection = false)} />
{:else}
<div class="dashboard">
	<FdaBanner {fdaLikelyNeeded} />
	<div class="tab-bar" class:fullscreen={isFullscreen} data-tauri-drag-region>
		<button
			class="tab-btn"
			class:active={activeTab === 'monitor'}
			onclick={() => (activeTab = 'monitor')}
		>
			<span class="tab-icon"><Icon name="monitor" size={11} strokeWidth={2.25} /></span>
			<span class="tab-label">MONITOR</span>
		</button>
		<button
			class="tab-btn"
			class:active={activeTab === 'review'}
			onclick={() => (activeTab = 'review')}
		>
			<span class="tab-icon"><Icon name="review" size={11} strokeWidth={2.25} /></span>
			<span class="tab-label">REVIEW</span>
			{#if reviewCount > 0}<span class="tab-count">{reviewCount}</span>{/if}
		</button>
		<button
			class="tab-btn"
			class:active={activeTab === 'history'}
			onclick={() => (activeTab = 'history')}
		>
			<span class="tab-icon"><Icon name="history" size={11} strokeWidth={2.25} /></span>
			<span class="tab-label">HISTORY</span>
		</button>
		<button
			class="tab-btn"
			class:active={activeTab === 'cost'}
			onclick={() => (activeTab = 'cost')}
		>
			<span class="tab-icon"><Icon name="cost" size={11} strokeWidth={2.25} /></span>
			<span class="tab-label">COST</span>
		</button>
		<button
			class="tab-btn"
			class:active={activeTab === 'memory'}
			onclick={() => (activeTab = 'memory')}
		>
			<span class="tab-icon"><Icon name="memory" size={11} strokeWidth={2.25} /></span>
			<span class="tab-label">MEMORY</span>
		</button>
		<!-- Drag handle: fills remaining space. The grip dots are absolutely
		     centered in the whole tab bar so they appear at the window midpoint.
		     Hidden in fullscreen where window dragging is unavailable. -->
		<div class="tab-drag-region" data-tauri-drag-region>
			{#if !isFullscreen}
				<span class="drag-dots" transition:fade={{ duration: 250 }}>⠿ ⠿ ⠿</span>
			{/if}
		</div>
		<SubscriptionUsage showPercentage={isFullscreen} />
		<div class="global-provider-filter"><ProviderFilter compact variant="select" /></div>
		<button
			class="tab-btn"
			class:active={activeTab === 'settings'}
			onclick={() => (activeTab = 'settings')}
		>
			<span class="tab-icon"><Icon name="settings" size={11} strokeWidth={2.25} /></span>
			<span class="tab-label">SETTINGS</span>
		</button>
	</div>

	<UpdateBanner onViewDetails={() => (activeTab = 'settings')} />

	{#if activeTab === 'review'}
	<main class="grid-container history-main review-main" in:fadeIn>
		<ReviewTab />
	</main>
	{:else if activeTab === 'history'}
	<main class="grid-container history-main" in:fadeIn>
		<SessionHistory {activeSessionIds} />
	</main>
	{:else if activeTab === 'cost'}
	<main class="grid-container history-main" in:fadeIn>
		<CostTracker />
	</main>
	{:else if activeTab === 'memory'}
	<main class="grid-container history-main" in:fadeIn>
		<MemoryViewer />
	</main>
	{:else if activeTab === 'settings'}
	<main class="grid-container history-main settings-main" in:fadeIn>
		<SettingsTab />
	</main>
	{:else}
	<main class="grid-container" class:dense={isDense} in:fadeIn>
		<div class="sections-container">
			<section class="system-section" in:flyIn|global={{ index: 0 }}>
				<div class="project-header page-head">
					<span class="project-name">System status</span>
					<button
						class="attention-inbox-count"
						class:empty={attentionItems.length === 0}
						title={attentionItems.length === 0 ? 'No high-confidence attention items' : `${attentionReturnTitle} — activate to jump to the newest item`}
						onclick={jumpToAttention}
						disabled={attentionItems.length === 0}
					>
						{attentionItems.length}{' '}<span class="attention-label">attention item{attentionItems.length === 1 ? '' : 's'}</span><span class="attention-label-short">attn</span>
					</button>
					<span class="project-count">{filteredSessions.length}</span>
					<button
						class="toggle-btn demo-toggle"
						class:active={demoActive}
						onclick={() => toggleDemoMode()}
						title="Try with Sample Data (Cmd+D)"
					>
						<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round">
							<path d="M10 2v7.31" />
							<path d="M14 2v7.31" />
							<path d="M8.5 2h7" />
							<path d="M14 9.3c.7.4 1.3.9 1.8 1.5l3.8 4.4a3 3 0 0 1-2.3 4.8H6.7a3 3 0 0 1-2.3-4.8l3.8-4.4c.5-.6 1.1-1.1 1.8-1.5" />
						</svg>
						<span class="demo-label">DEMO</span>
					</button>
					{#if isTauri()}
						<button
							class="toggle-btn mobile-connect-btn"
							onclick={() => (showQRModal = true)}
							title="Connect Mobile Device"
						>
							<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
								<rect x="5" y="2" width="14" height="20" rx="2" ry="2" />
								<line x1="12" y1="18" x2="12.01" y2="18" />
							</svg>
							<span class="mobile-label">MOBILE</span>
						</button>
					{/if}
					<div class="header-spacer"></div>
					<Select
						class="monitor-sort"
						options={sortOptions}
						value={sortMode}
						ariaLabel="Sort sessions"
						onchange={(next) => (sortState = chooseMonitorSort(sortState, next))}
					/>
					<div class="view-toggle">
						<button
							class="toggle-btn"
							class:active={isCompact}
							onclick={() => isCompact = !isCompact}
							title={isDense ? 'One line per session' : 'Compact View'}
						>
							<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
								<polyline points="4 14 10 14 10 20" />
								<polyline points="20 10 14 10 14 4" />
								<line x1="14" y1="10" x2="21" y2="3" />
								<line x1="3" y1="21" x2="10" y2="14" />
							</svg>
						</button>
					</div>
					{#if isDense}
						<div class="view-toggle" role="group" aria-label="Text size">
							<button
								type="button"
								class="toggle-btn font-btn smaller"
								onclick={() => stepDenseFont(-1)}
								disabled={denseFontStep <= 0}
								title={`Smaller text (${Math.round(denseFontScale * 100)}%)`}
								aria-label="Smaller text"
							>A−</button>
							<button
								type="button"
								class="toggle-btn font-btn larger"
								onclick={() => stepDenseFont(1)}
								disabled={denseFontStep >= DENSE_FONT_SCALES.length - 1}
								title={`Larger text (${Math.round(denseFontScale * 100)}%)`}
								aria-label="Larger text"
							>A+</button>
						</div>
					{/if}
					<div class="view-toggle">
						<button 
							class="toggle-btn" 
							class:active={viewMode === 'project' && !isTree} 
							onclick={() => setViewMode('project')}
							title="Group by Project"
						>
							<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round">
								<line x1="8" y1="6" x2="21" y2="6"></line>
								<line x1="8" y1="12" x2="21" y2="12"></line>
								<line x1="8" y1="18" x2="21" y2="18"></line>
								<line x1="3" y1="6" x2="3.01" y2="6"></line>
								<line x1="3" y1="12" x2="3.01" y2="12"></line>
								<line x1="3" y1="18" x2="3.01" y2="18"></line>
							</svg>
						</button>
						<button 
							class="toggle-btn" 
							class:active={viewMode === 'all' && !isTree} 
							onclick={() => setViewMode('all')}
							title="Show All"
						>
							<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
								<rect x="3" y="3" width="7" height="7" rx="1" />
								<rect x="14" y="3" width="7" height="7" rx="1" />
								<rect x="14" y="14" width="7" height="7" rx="1" />
								<rect x="3" y="14" width="7" height="7" rx="1" />
							</svg>
						</button>
						<button
							class="toggle-btn"
							class:active={viewMode === 'dense' && !isTree}
							onclick={() => setViewMode('dense')}
							title="Dense: project tiles, one row per session"
						>
							<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
								<rect x="3" y="3" width="18" height="18" rx="1" />
								<line x1="7" y1="8" x2="17" y2="8" />
								<line x1="7" y1="12" x2="17" y2="12" />
								<line x1="7" y1="16" x2="17" y2="16" />
							</svg>
						</button>
					</div>
				</div>
				
				{#if filteredSessions.length > 0}
					<div class="system-status-container">
						<StatusBar total={filteredSessions.length} summary={filteredSummary} dense={isDense} />
					</div>
				{/if}
				<StaleSessionsNotice stale={sessionsStale} {staleProviders} />
				<HarnessNotice report={demoActive ? null : $harnessDoctor} unreadable={unreadableSources} />
				<HiddenSessionsNotice hidden={hiddenClaudeSessions} />
			</section>

			{#if filteredSessions.length === 0 && !$sessionsLoaded && !sessionsStale}
				<ScanningState providers={$providerFilter === 'all' ? PROVIDERS : PROVIDERS.filter((p) => p.id === $providerFilter)} />
			{:else if filteredSessions.length === 0}
				<div class="empty-state">
					<div class="empty-visual">
						<div class="empty-orb">
							<div class="orb-core"></div>
							<div class="orb-ring ring-1"></div>
							<div class="orb-ring ring-2"></div>
							<div class="orb-ring ring-3"></div>
						</div>
					</div>
					<div class="empty-content">
						<h2>{$providerFilter === 'all' ? 'No sessions' : `No ${providerFilterLabel($providerFilter)} sessions`}</h2>
						<p>{ $providerFilter === 'all' ? 'Start a Claude Code, Codex, or Cursor Agent session' : `Start a ${providerFilterLabel($providerFilter)} session` }</p>
						<div class="empty-hint">
							<span class="hint-icon">
								<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
									<circle cx="12" cy="12" r="10" />
									<path d="M12 16v-4" />
									<path d="M12 8h.01" />
								</svg>
							</span>
							Sessions are detected automatically
						</div>
					</div>
				</div>
			{:else}

				{#if isTree}
					<SessionTree sessions={treeSessions} onexpand={handleExpand} />
				{:else if viewMode === 'dense'}
					<DenseBoard
						groups={projectGroups}
						useGroupOrder={sortMode !== 'attention'}
						compareSessions={sortMode === 'last-active' ? byLastActive : undefined}
						compact={isCompact}
						fontScale={denseFontScale}
						onexpand={handleExpand}
						onstop={handleStop}
						onopen={(session) => handleOpen(session)}
					/>
				{:else if viewMode === 'project'}
					{#each projectGroups as group, gi (group.path)}
						{@const baseIdx = projectOffsets[gi] ?? 0}
						<section class="project-section" in:flyIn|global={{ index: baseIdx }} animate:listFlip={{ duration: 400 }}>
							<div class="project-header">
								<span class="project-name" title={group.path}>{group.displayName}</span>
								<span class="project-count">
									{group.attention.length + group.idle.length + group.working.length + group.unknown.length}
								</span>
							</div>

							<div class="status-groups">
								{#each buckets as bucket, bi}
									{@const bucketSessions = group[bucket.id]}
									{@const bucketIdx = baseIdx + 1 + bucketStart(group, bi)}
								<div class="status-group" class:empty={bucketSessions.length === 0} class:compact={isCompact}>
									<div class="status-header {bucket.id}">
										<span class="status-indicator {bucket.id}"></span>
										<span class="status-title">{bucket.label}</span>
										<span class="status-count">{bucketSessions.length}</span>
									</div>
									<div class="session-grid">
						{#each bucketSessions as session, i (sessionKeyOf(session))}
											<div
												class="card-wrapper"
												in:flyIn|global={{ index: bucketIdx + i }}
												animate:listFlip={{ duration: 400 }}
											>
												<SessionCard
													{session}
													compact={isCompact}
													onexpand={() => handleExpand(session)}
													onstop={() => handleStop(session)}
													onopen={() => handleOpen(session)}
													onrename={() => showRenameHint = true}
												/>
											</div>
										{/each}
									</div>
								</div>
								{/each}
							</div>
						</section>
					{/each}
				{:else}
					{#each allStatusGroups as group, gi (group.id)}
						{@const baseIdx = allGroupOffsets[gi] ?? 0}
						<section class="project-section" in:flyIn|global={{ index: baseIdx }} animate:listFlip={{ duration: 400 }}>
							<div class="status-header all-view {group.type}">
								<span class="status-indicator {group.type}"></span>
								<span class="project-name">{group.label}</span>
								<span class="project-count">{group.sessions.length}</span>
							</div>

							<div class="all-sessions-grid" class:compact={isCompact}>
					{#each group.sessions as session, i (sessionKeyOf(session))}
									<div
										class="card-wrapper"
										in:flyIn|global={{ index: baseIdx + 1 + i }}
										animate:listFlip={{ duration: 400 }}
									>
										<SessionCard
											{session}
											compact={isCompact}
											onexpand={() => handleExpand(session)}
											onstop={() => handleStop(session)}
											onopen={() => handleOpen(session)}
											onrename={() => showRenameHint = true}
										/>
									</div>
								{/each}
							</div>
						</section>
					{/each}
				{/if}
			{/if}
		</div>
	</main>
	{/if}

	{#if expandedSession && providerOf(expandedSession) === 'reported'}
		<ReportedSessionOverlay session={expandedSession} onclose={handleClose} />
	{:else if expandedSession}
		<ExpandedCardOverlay
			session={expandedSession}
			{conversation}
			loadError={conversationError}
			{conversationsOff}
			onretry={retryConversation}
			onclose={handleClose}
			onstop={() => handleStop(expandedSession)}
			onopen={() => handleOpen(expandedSession)}
		/>
	{/if}

	{#if showQRModal}
		<QRCodeModal onclose={() => (showQRModal = false)} />
	{/if}

	<ToastNotifications />
	<DebugConsole visible={showDebugConsole} onclose={() => (showDebugConsole = false)} />

	{#if showRenameHint}
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div class="rename-hint-backdrop" transition:fade={{ duration: 150 }} onclick={() => showRenameHint = false}>
			<div class="rename-hint-modal" onclick={(e) => e.stopPropagation()}>
				<div class="rename-hint-header">
					<span class="rename-hint-icon">
						<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
							<path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7" />
							<path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z" />
						</svg>
					</span>
					<span class="rename-hint-title">Rename Session</span>
				</div>
				<p class="rename-hint-text">Use the <code>/rename</code> command in your Claude Code session to rename it.</p>
				<div class="rename-hint-example">/rename my-task-name</div>
				<p class="rename-hint-sub">The new name will automatically appear in c9watch.</p>
				<button type="button" class="rename-hint-close" onclick={() => showRenameHint = false}>GOT IT</button>
			</div>
		</div>
	{/if}
</div>
{/if}

<style>
	.dashboard {
		display: flex;
		flex-direction: column;
		height: 100vh;
		width: 100vw;
		overflow: hidden;
		background: var(--bg-base);
	}

	.tab-bar {
		height: 28px;
		width: 100%;
		flex-shrink: 0;
		display: flex;
		align-items: stretch;
		background: transparent;
		z-index: 1000;
		position: relative;
		/* Left padding clears the macOS traffic light buttons (~80px) on
		   titleBarStyle: Overlay windows. Right padding matches. */
		padding: 0 var(--space-md) 0 80px;
		transition: padding-left 0.35s ease;
		/* Make the whole bar draggable (including the 80px padding over the
		   traffic lights). Child buttons opt out via -webkit-app-region: no-drag. */
		-webkit-app-region: drag;
	}

	/* Fills the right portion of the tab bar — draggable window handle area.
	   Must use -webkit-app-region: drag (not just data-tauri-drag-region attr)
	   for Tauri to actually recognize the drag zone. */
	.tab-drag-region {
		flex: 1;
		display: flex;
		align-items: center;
		justify-content: center;
		-webkit-app-region: drag;
		cursor: grab;
	}

	.global-provider-filter { display: flex; align-items: center; padding: 0 var(--space-sm); -webkit-app-region: no-drag; }

	/* Grip indicator — absolutely centered in the full window width.
	   pointer-events: none so it never blocks tab button clicks. */
	.drag-dots {
		position: absolute;
		left: 50%;
		top: 50%;
		transform: translate(-50%, -50%);
		font-size: 14px;
		letter-spacing: 3px;
		color: var(--text-muted);
		opacity: 0.5;
		user-select: none;
		line-height: 1;
		pointer-events: none;
		transition: opacity var(--transition-fast);
	}

	.tab-drag-region:hover .drag-dots {
		opacity: 0.85;
	}

	/* With the REVIEW tab the tabs reach the window's middle below this
	   width, where the centered grip would sit on them. The region still
	   drags the window. At 768px and below the tabs are hidden. */
	@media (min-width: 769px) and (max-width: 1100px) {
		.drag-dots {
			display: none;
		}
	}

	.tab-btn {
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 0 var(--space-md);
		background: transparent;
		border: none;
		border-bottom: 2px solid transparent;
		color: var(--text-muted);
		cursor: pointer;
		font-family: var(--font-pixel);
		font-size: 11px;
		letter-spacing: 0.06em;
		transition: color 80ms ease-out, border-bottom-color 80ms ease-out;
		-webkit-app-region: no-drag;
	}

	.tab-btn:hover {
		color: var(--text-secondary);
	}

	.tab-btn.active {
		color: var(--text-primary);
		border-bottom-color: var(--text-primary);
	}

	.tab-icon {
		display: flex;
		opacity: 0.8;
	}

	.tab-btn.active .tab-icon {
		opacity: 1;
	}

	.grid-container {
		flex: 1;
		overflow-y: auto;
		padding: var(--space-xl);
	}

	.history-main {
		overflow: hidden;
		display: flex;
		flex-direction: column;
	}

	.history-main.review-main {
		padding: 0;
	}

	.tab-count {
		color: var(--accent-amber);
		font-family: var(--font-mono);
		margin-left: 6px;
	}

	.history-main.settings-main {
		padding-right: var(--space-md);
	}

	.sections-container {
		display: flex;
		flex-direction: column;
		gap: 40px;
		margin: 0 auto;
		width: 100%;
	}

	.project-section {
		display: flex;
		flex-direction: column;
		gap: var(--space-lg);
	}

	.project-header {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		padding-bottom: 10px;
		border-bottom: 1px solid var(--border-default);
	}

	/* The page's own header outranks the project headings under it. */
	.project-header.page-head {
		height: var(--page-header-height);
		padding-bottom: var(--space-md);
		margin-bottom: var(--space-lg);
		border-bottom-color: var(--text-primary);
	}

	.page-head .project-name {
		order: -2;
		font-size: 22px;
		white-space: nowrap;
	}

	.page-head .project-count {
		order: -1;
		font-size: 18px;
	}

	.project-name {
		font-family: var(--font-pixel);
		font-size: 16px;
		font-weight: 600;
		color: var(--text-primary);
		text-transform: uppercase;
		letter-spacing: 0.08em;
		line-height: 1;
	}

	/* Single-color like the health badges: count text carries the meaning. */
	.attention-inbox-count {
		font-family: var(--font-pixel);
		font-size: 10px;
		font-weight: 500;
		letter-spacing: 0.06em;
		text-transform: uppercase;
		color: var(--text-secondary);
		border: 1px solid var(--border-default);
		background: transparent;
		padding: 3px 6px;
		white-space: nowrap;
		cursor: pointer;
	}

	.attention-inbox-count:disabled {
		cursor: default;
	}

	.attention-inbox-count.empty {
		color: var(--text-muted);
		border-color: var(--border-default);
		background: transparent;
	}

	.project-count {
		font-family: var(--font-pixel);
		font-size: 14px;
		font-weight: 500;
		line-height: 1;
		color: var(--text-muted);
	}

	.status-groups {
		display: flex;
		flex-direction: row;
		gap: var(--space-xl);
		overflow-x: auto;
		padding-bottom: var(--space-lg);
	}

	.status-group {
		display: flex;
		flex-direction: column;
		gap: var(--space-md);
		min-width: 350px;
		max-width: 560px;
		flex: 1;
	}

	.status-header {
		display: flex;
		align-items: center;
		padding: 6px var(--space-md);
		background: rgba(255, 255, 255, 0.04);
		border-left: 2px solid var(--border-default);
		gap: var(--space-sm);
	}

	.status-header.attention { border-left-color: var(--status-permission); }
	.status-header.idle { border-left-color: var(--status-input); }
	.status-header.working { border-left-color: var(--status-working); }
	.status-header.connecting { border-left-color: var(--status-connecting); }
	.status-header.unknown { border-left-color: var(--text-muted); }

	.status-header.all-view {
		background: transparent;
		padding: 0 0 10px;
		border-left: none;
		border-bottom: 1px solid var(--border-default);
	}

	.status-group.empty {
		opacity: 0.5;
	}

	.status-group.empty .status-header {
		background: transparent;
		border-left-style: dashed;
	}

	.status-indicator {
		width: 6px;
		height: 6px;
	}

	.status-indicator.attention {
		background: var(--status-permission);
	}

	.status-indicator.idle {
		background: var(--status-input);
	}

	.status-indicator.working {
		background: var(--status-working);
	}

	.status-indicator.connecting {
		background: var(--status-connecting);
	}

	.status-indicator.unknown {
		background: var(--text-muted);
	}

	.status-title {
		font-family: var(--font-mono);
		font-size: 12px;
		font-weight: 500;
		color: var(--text-secondary);
		text-transform: uppercase;
		letter-spacing: 0.1em;
	}

	.status-count {
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
	}

	.session-grid {
		display: flex;
		flex-direction: column;
		gap: var(--space-md);
	}

	/* Empty State */
	.empty-state {
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		height: 100%;
		text-align: center;
		gap: var(--space-3xl);
		max-width: 1200px;
		margin: 0 auto;
		padding: var(--space-3xl) 0;
	}

	.empty-visual {
		position: relative;
		width: 80px;
		height: 80px;
		border: 1px solid var(--border-default);
		display: flex;
		align-items: center;
		justify-content: center;
	}

	.empty-orb {
		position: relative;
		width: 100%;
		height: 100%;
		display: flex;
		align-items: center;
		justify-content: center;
	}

	.orb-core {
		width: 8px;
		height: 8px;
		background: var(--text-muted);
		animation: pulse-glow 2s linear infinite;
	}

	.orb-ring {
		display: none;
	}

	.empty-content {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: var(--space-md);
	}

	.empty-content h2 {
		font-family: var(--font-pixel-grid);
		font-size: 18px;
		font-weight: 500;
		color: var(--text-primary);
		text-transform: uppercase;
		letter-spacing: 0.15em;
	}

	.empty-content p {
		font-family: var(--font-mono);
		font-size: 14px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.empty-hint {
		display: inline-flex;
		align-items: center;
		gap: var(--space-sm);
		margin-top: var(--space-md);
		padding: var(--space-sm) var(--space-lg);
		border: 1px solid var(--border-default);
		font-family: var(--font-mono);
		font-size: 13px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.hint-icon {
		display: flex;
		color: var(--text-muted);
	}



	.header-spacer {
		flex: 1;
	}

	/* Same box as .view-toggle: square, 34px high, muted mono label. The
	   native look is off, so the arrow is drawn here. */
	.view-toggle {
		display: flex;
		gap: var(--space-xs);
		background: rgba(255, 255, 255, 0.03);
		padding: 2px;
		border: 1px solid var(--border-default);
	}

	.toggle-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 28px;
		height: 28px;
		border: 1px solid transparent;
		background: transparent;
		color: var(--text-muted);
		cursor: pointer;
		transition: color var(--transition-fast), background-color var(--transition-fast), border-color var(--transition-fast);
	}

	.toggle-btn:hover {
		color: var(--text-secondary);
		background: rgba(255, 255, 255, 0.05);
	}

	.toggle-btn.active {
		color: var(--text-primary);
		background: rgba(255, 255, 255, 0.1);
		border-color: var(--border-default);
	}

	.all-sessions-grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(350px, 1fr));
		gap: var(--space-md);
	}

	.all-sessions-grid.compact {
		grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
		gap: var(--space-md);
	}

	.toggle-divider {
		width: 1px;
		background: var(--border-default);
		margin: 2px 4px;
	}

	.demo-toggle {
		width: auto;
		padding: 0 var(--space-sm);
		gap: 6px;
	}

	.demo-toggle:hover {
		color: var(--text-primary);
	}

	.demo-toggle.active {
		background: var(--accent-amber);
		color: #000;
		border-color: var(--accent-amber);
	}

	.demo-label {
		font-family: var(--font-pixel);
		font-size: 10px;
		font-weight: 500;
		letter-spacing: 0.06em;
	}

	.mobile-connect-btn {
		width: auto;
		padding: 0 var(--space-sm);
		gap: 6px;
	}

	.mobile-connect-btn:hover {
		color: var(--text-primary);
	}

	.mobile-label {
		font-family: var(--font-pixel);
		font-size: 10px;
		font-weight: 500;
		letter-spacing: 0.06em;
	}

	.demo-badge {
		font-family: var(--font-mono);
		font-size: 10px;
		font-weight: 700;
		color: var(--accent-amber);
		background: rgba(var(--accent-amber-rgb), 0.12);
		padding: 2px 6px;
		border: 1px solid var(--accent-amber);
		text-transform: uppercase;
		letter-spacing: 0.1em;
		line-height: 1;
	}

	.empty-header-row {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		width: 100%;
	}

	.empty-header-row :global(.status-bar) {
		flex: 1;
	}

	/* ── Dense view: every pixel goes to sessions ─────────────── */
	.grid-container.dense {
		padding: var(--space-sm) var(--space-md) var(--space-md);
	}

	.dense .sections-container {
		gap: 6px;
	}

	.dense .system-section {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.dense .system-section .project-header {
		gap: var(--space-sm);
		height: auto;
		padding-bottom: 6px;
		margin-bottom: 0;
		border-bottom-color: var(--border-default);
	}

	.dense .view-toggle .toggle-btn {
		width: 24px;
		height: 24px;
	}

	.attention-label-short { display: none; }

	.font-btn {
		font-family: var(--font-mono);
		font-weight: 700;
		line-height: 1;
		letter-spacing: -0.02em;
	}

	.font-btn.smaller { font-size: 10px; }
	.font-btn.larger { font-size: 13px; }

	.font-btn:disabled {
		opacity: 0.35;
		cursor: default;
		background: transparent;
	}

	/* ── Fullscreen: align tab padding with content padding ────── */
	/* In macOS native fullscreen the traffic lights are gone. Replace the
	   80px clearance with var(--space-xl) to match the grid-container padding. */
	.tab-bar.fullscreen {
		padding-left: var(--space-xl);
	}

	/* ── Mobile Responsive ─────────────────────────────────────── */
	@media (max-width: 768px) {
		.tab-bar {
			height: 28px;
		}

		.tab-btn {
			display: none;
		}

		.grid-container {
			padding: var(--space-md);
		}

		.sections-container {
			gap: var(--space-xl);
		}

		.project-header {
			flex-wrap: wrap;
			gap: var(--space-sm);
		}

		.project-name {
			font-size: 16px;
		}

		.project-count {
			font-size: 14px;
		}

		.project-header.page-head {
			min-height: 47px;
		}

		.page-head .project-name {
			font-size: 16px;
		}

		.page-head .project-count {
			font-size: 14px;
		}

		/* Stack status groups vertically on mobile */
		.status-groups {
			flex-direction: column;
			overflow-x: visible;
			padding-bottom: 0;
		}

		.status-group {
			min-width: 0;
			max-width: 100%;
		}

		/* Single column grid. minmax(0, …) lets the column shrink below the
		   cards' unwrapped text width instead of pushing them off screen. */
		.all-sessions-grid {
			grid-template-columns: minmax(0, 1fr);
		}

		.all-sessions-grid.compact {
			grid-template-columns: minmax(0, 1fr);
		}

		.view-toggle {
			padding: 1px;
		}

		/* Narrow: the arrow only, so the header stays on one line. The
		   label is still the accessible name and the menu still has text. */
		.project-header :global(.monitor-sort) {
			grid-template-columns: 36px;
		}

		.project-header :global(.monitor-sort .trigger) {
			width: 36px;
			height: 36px;
			padding: 0;
			justify-content: center;
		}

		.project-header :global(.monitor-sort .label) {
			display: none;
		}

		/* The short attention label makes room for the sort control. */
		.system-section .attention-label { display: none; }
		.system-section .attention-label-short { display: inline; }

		.toggle-btn {
			width: 32px;
			height: 32px;
		}

		.toggle-btn.demo-toggle {
			width: auto;
			padding: 0 var(--space-xs);
		}

		/* Dense: header controls on one line, tiles nearly edge to edge. */
		.grid-container.dense {
			padding: 6px;
		}

		.dense .attention-label { display: none; }
		.dense .attention-label-short { display: inline; }

		/* Tighter gaps keep all controls on one line down to 360px. */
		.dense .system-section .project-header { gap: 4px; }
		.dense .view-toggle { gap: 0; }

		.dense .system-section .project-name,
		.dense .system-section .project-count,
		.dense .demo-label,
		.dense .mobile-label {
			display: none;
		}

		.dense .view-toggle .toggle-btn {
			width: 30px;
			height: 30px;
		}
	}

	/* ── Rename Hint Modal ───────────────────────────────────────── */
	.rename-hint-backdrop {
		position: fixed;
		inset: 0;
		background: var(--bg-overlay);
		display: flex;
		align-items: center;
		justify-content: center;
		z-index: 2000;
	}

	.rename-hint-modal {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: var(--space-md);
		padding: var(--space-2xl) var(--space-2xl);
		background: var(--bg-card);
		border: 1px solid var(--border-default);
		box-shadow: 0 20px 50px rgba(0, 0, 0, 0.5);
		max-width: 380px;
		width: 100%;
	}

	.rename-hint-header {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
	}

	.rename-hint-icon {
		color: var(--text-muted);
	}

	.rename-hint-title {
		font-family: var(--font-pixel);
		font-size: 16px;
		font-weight: 600;
		color: var(--text-primary);
		text-transform: uppercase;
		letter-spacing: 0.1em;
	}

	.rename-hint-text {
		font-family: var(--font-mono);
		font-size: 13px;
		color: var(--text-secondary);
		text-align: center;
		margin: 0;
		line-height: 1.5;
	}

	.rename-hint-text code {
		font-family: var(--font-mono);
		color: var(--text-primary);
		background: var(--bg-elevated);
		padding: 2px 6px;
		border: 1px solid var(--border-default);
	}

	.rename-hint-example {
		font-family: var(--font-mono);
		font-size: 14px;
		color: var(--status-input);
		background: var(--bg-elevated);
		padding: 8px 16px;
		border: 1px solid var(--border-default);
		letter-spacing: 0.02em;
		width: 100%;
		text-align: center;
	}

	.rename-hint-sub {
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		text-align: center;
		margin: 0;
	}

	.rename-hint-close {
		font-family: var(--font-mono);
		font-size: 11px;
		font-weight: 600;
		color: var(--bg-base);
		background: var(--text-primary);
		border: 1px solid var(--text-primary);
		padding: 6px 24px;
		text-transform: uppercase;
		letter-spacing: 0.1em;
		cursor: pointer;
		transition: all var(--transition-fast);
		margin-top: var(--space-xs);
	}

	.rename-hint-close:hover {
		background: var(--text-secondary);
		border-color: var(--text-secondary);
	}
</style>
