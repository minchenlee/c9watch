<script module lang="ts">
	import { SvelteMap } from 'svelte/reactivity';
	import type { SubagentInfo } from '$lib/stores/subagents';

	export interface SubagentTranscript {
		id: string;
		agentType: string;
		description: string;
		parentSessionId: string;
		startedAt: string;
		completedAt: string | null;
		status: 'running' | 'completed';
		prompt: string;
		result: string | null;
		agentId: string | null;
		totalTokens: number | null;
		toolUses: number | null;
		durationMs: number | null;
	}

	interface PreviewState {
		selection: SubagentInfo | null;
		transcript: SubagentTranscript | null;
		loading: boolean;
		error: string | null;
	}

	// Per-parent-session preview state. Module-scoped so re-renders triggered
	// by store updates (new JSONL events) don't reset what the user had open.
	const previewStateBySession = new SvelteMap<string, PreviewState>();
</script>

<script lang="ts">
	import Icon from '$lib/components/ui/Icon.svelte';
	import { projectLabel, worktreeLabel } from '$lib/project-group';
	import { onMount, tick, untrack } from 'svelte';
	import { fade, flyIn, flyInX } from '$lib/transitions';
	import { getSubagentTranscript } from '$lib/data/api';
	import type { Session, Conversation } from '$lib/types';
	import { SessionStatus } from '$lib/types';
	import MessageBubble from './MessageBubble.svelte';
	import { isStatusUncertain, uncertainStatusTitle } from '$lib/harness-utils';
	import ConversationControls from './ConversationControls.svelte';
	import ConversationMetadata from './ConversationMetadata.svelte';
	import ConversationOverlay from './ConversationOverlay.svelte';
	import MessageNavMap from './MessageNavMap.svelte';
	import TodoPanel from './TodoPanel.svelte';
	import ActivityPanel from './ActivityPanel.svelte';
	import { MediaQuery } from 'svelte/reactivity';
	import { activityRefreshFor, sessionActivity, setActivityRefresh, type SessionActivityState } from '$lib/stores/activity';
	import { hasActivity, toolCallFacts, toolUseIdOf } from '$lib/activity-utils';
	import { pairToolCalls, resultFoldedIn } from '$lib/tool-calls';
	import ToolCallRow from './ToolCallRow.svelte';
	import SessionTimelineList from './SessionTimelineList.svelte';
	import SessionViewSwitch from './SessionViewSwitch.svelte';
	import TimelineEventInspector from './TimelineEventInspector.svelte';
	import { SessionTimelineView } from '$lib/session-timeline-view.svelte';
	import { createSlidingWindow } from '$lib/slidingWindow.svelte';
	import { currentConversation, expandedSessionId, codexSubagentsByParent, codexVisibleParentByChild } from '$lib/stores/sessions';
	import { visibleSubagentsBySession } from '$lib/stores/subagents';
	import { formatTokens } from '$lib/cost-utils';
	import { formatTimeSince, formatDurationMs } from '$lib/time-utils';
	import { getSessionStatusColor, statusTextColor, getSessionStatusLabel, getSubagentStatusColor, getSubagentStatusLabel } from '$lib/status-utils';
	import { isTauri } from '$lib/ws';
	import ProviderBadge from './ProviderBadge.svelte';
	import { canSessionAction, providerFilterLabel, providerOf, providerSessionKey, sessionKeyOf, sessionReturnKind } from '$lib/provider';
	import { isMessageVisible, isNavItem } from '$lib/message-filters';
	import { sessionDisplayTitle } from '$lib/session-utils';
	import ConversationLoadBar from './ConversationLoadBar.svelte';
	import ConversationFind, { type FoundMessage } from './ConversationFind.svelte';
	import EndedSessionNotice from './EndedSessionNotice.svelte';
	import PendingRequestPanel from './PendingRequestPanel.svelte';

	interface Props {
		session: Session;
		conversation: Conversation | null;
		loadError?: string | null;
		/** The desktop does not serve conversations to remote devices. */
		conversationsOff?: boolean;
		onretry?: () => void;
		onclose?: () => void;
		onstop?: () => void;
		onopen?: () => void;
		onrename?: () => void;
		/** The session is gone from the Monitor; this is its last state. */
		ended?: boolean;
	}

	let { session, conversation, loadError = null, conversationsOff = false, onretry, onclose, onstop, onopen, onrename, ended = false }: Props = $props();

	// Activity of this session: the side panel's summary, and the duration,
	// failure and changed files of the conversation's tool rows. The side
	// column is hidden below this width; then nothing is read.
	const narrow = new MediaQuery('(max-width: 768px)', false);
	let activityState = $state<SessionActivityState | null>(null);
	$effect(() => {
		if (narrow.current) {
			activityState = null;
			return;
		}
		return sessionActivity.subscribe((value) => (activityState = value));
	});
	// Fast refreshes while the tool rows (which carry the facts) or the
	// timeline are shown, slow ones while only the summary panel is open (or,
	// for a working session, until it has events and a panel), none otherwise.
	$effect(() => {
		setActivityRefresh(
			activityRefreshFor({
				narrow: narrow.current,
				showTools,
				panelShown: activityShown,
				panelCollapsed: activityCollapsed,
				working: session.status === SessionStatus.Working,
				timelineOpen: timelineView.open
			})
		);
		return () => setActivityRefresh('off');
	});
	// The store holds one session; never use another session's activity.
	let activity = $derived(activityState?.sessionKey === sessionKeyOf(session) ? activityState.activity : null);
	let callFacts = $derived(toolCallFacts(activity?.events));
	let toolPairing = $derived(pairToolCalls(conversation?.messages, callFacts));
	let projectPath = $derived(activity?.projectPath ?? session.projectPath);
	let activityShown = $derived(hasActivity(activity));
	let activityCollapsed = $state(false);

	let messagesContainer = $state<HTMLDivElement>(undefined!);
	// The conversation whose end was scrolled to. The overlay stays when another
	// session is shown in it, and that one starts at its own end.
	let conversationKey = $derived(conversation ? providerSessionKey(conversation.provider, conversation.sessionId) : null);
	let scrolledFor = $state<string | null>(null);
	let hasScrolledToBottom = $derived(conversationKey !== null && scrolledFor === conversationKey);
	let showTools = $state(false);
	let showThinking = $state(true);
	let idCopied = $state(false);
	let tooltipText = $state('');
	let tooltipX = $state(0);
	let tooltipY = $state(0);
	let navCollapsed = $state(false);
	let tasksCollapsed = $state(false);
	let overlayLayout = $state<HTMLDivElement>();
	const SIDE_STORAGE_KEY = 'c9watch.overlaySideWidth';
	const SIDE_MIN = 240;
	const SIDE_MAX = 560;
	const SIDE_DEFAULT = 320;

	function clampSideWidth(value: number): number {
		const layoutWidth = overlayLayout?.clientWidth ?? 0;
		const max = layoutWidth > 0 ? Math.min(SIDE_MAX, Math.max(SIDE_MIN, Math.floor(layoutWidth * 0.45))) : SIDE_MAX;
		return Math.round(Math.min(max, Math.max(SIDE_MIN, value)));
	}

	function readSideWidth(): number {
		try {
			const raw = Number(localStorage.getItem(SIDE_STORAGE_KEY));
			if (Number.isFinite(raw) && raw > 0) return clampSideWidth(raw);
		} catch {
			/* localStorage may be unavailable */
		}
		return SIDE_DEFAULT;
	}

	let sideWidth = $state(typeof window !== 'undefined' ? readSideWidth() : SIDE_DEFAULT);
	let sideDragging = $state(false);
	let sideDrag = { x: 0, width: SIDE_DEFAULT };

	function persistSideWidth(width: number) {
		sideWidth = clampSideWidth(width);
		try {
			localStorage.setItem(SIDE_STORAGE_KEY, String(sideWidth));
		} catch {
			/* ignore quota / private mode */
		}
	}

	function onSidePointerDown(event: PointerEvent) {
		if (event.button !== 0) return;
		event.preventDefault();
		event.stopPropagation();
		sideDragging = true;
		sideDrag = { x: event.clientX, width: sideWidth };
		(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
	}

	function onSidePointerMove(event: PointerEvent) {
		if (!sideDragging) return;
		sideWidth = clampSideWidth(sideDrag.width + (sideDrag.x - event.clientX));
	}

	function onSidePointerUp(event: PointerEvent) {
		if (!sideDragging) return;
		sideDragging = false;
		persistSideWidth(sideWidth);
		try {
			(event.currentTarget as HTMLElement).releasePointerCapture(event.pointerId);
		} catch {
			/* already released */
		}
	}

	function onSideDblClick() {
		persistSideWidth(SIDE_DEFAULT);
	}

	function onSideKeydown(event: KeyboardEvent) {
		if (event.key === 'ArrowLeft') {
			event.preventDefault();
			persistSideWidth(sideWidth + 16);
		} else if (event.key === 'ArrowRight') {
			event.preventDefault();
			persistSideWidth(sideWidth - 16);
		} else if (event.key === 'Home') {
			event.preventDefault();
			persistSideWidth(SIDE_MIN);
		} else if (event.key === 'End') {
			event.preventDefault();
			persistSideWidth(SIDE_MAX);
		}
	}
	// Only stagger the first batch of messages when the overlay mounts;
	// subsequent streaming/polling of new messages should NOT animate.
	let initialStaggerDone = $state(false);

	function tipEnter(text: string) { tooltipText = text; }
	function tipLeave() { tooltipText = ''; }
	function tipMove(e: MouseEvent) { tooltipX = e.clientX + 12; tooltipY = e.clientY + 12; }

	const sw = createSlidingWindow();
	let found = $state<FoundMessage | null>(null);
	let target = $derived({ sessionId: session.id, provider: providerOf(session) });

	let visibleMessages = $derived.by(() => {
		if (!conversation) return [];
		return sw.sliceMessages(conversation.messages);
	});

	let navItemCount = $derived.by(() => {
		if (!conversation) return 0;
		return conversation.messages.filter(msg => isNavItem(msg, showTools, showThinking)).length;
	});

	// Stagger messages only on the overlay's first render. After that,
	// streaming/polling appends new messages — those should appear instantly.
	function messageIn(node: Element, params: { index: number }) {
		if (initialStaggerDone) return fade(node, { duration: 0 });
		return flyIn(node, { index: params.index, y: 6, stride: 20, duration: 200 });
	}

	onMount(() => {
		// Give the first paint of visible messages time to stagger in,
		// then disable the animation so new streamed messages just appear.
		setTimeout(() => { initialStaggerDone = true; }, 600);
	});

	function handleScroll() {
		if (!messagesContainer || !conversation) return;
		sw.handleScroll(messagesContainer, conversation.messages.length);
	}

	async function onExpandToIndex(index: number) {
		if (!messagesContainer || !conversation) return;
		await sw.scrollToIndex(index, messagesContainer, conversation.messages.length);
	}

	async function jumpToMessage(index: number) {
		if (!messagesContainer || !conversation) return;
		await sw.scrollToIndex(index, messagesContainer, conversation.messages.length, { behavior: 'auto', block: 'center' });
	}

	$effect(() => {
		if (!conversation) scrolledFor = null;
		if (conversation && conversation.messages.length > 0 && messagesContainer) {
			if (!hasScrolledToBottom) {
				sw.reset(conversation.messages.length);
				const key = conversationKey;
				tick().then(() => {
					if (!messagesContainer || conversationKey !== key) return;
					messagesContainer.scrollTop = messagesContainer.scrollHeight;
					scrolledFor = key;
				});
			} else {
				// Auto-scroll logic for new messages
				const isAtBottom =
					messagesContainer.scrollHeight - messagesContainer.scrollTop - messagesContainer.clientHeight < 150;
				if (isAtBottom) {
					untrack(() => sw.followLatest(conversation.messages.length));
					tick().then(() => {
						messagesContainer.scrollTop = messagesContainer.scrollHeight;
					});
				}
			}
		}
	});

	// The request panel takes height from the messages: keep the end in view.
	let areaHeight = $state(0);
	let previousHeight = 0;
	$effect(() => {
		const shrunk = previousHeight - areaHeight;
		previousHeight = areaHeight;
		if (!hasScrolledToBottom || shrunk <= 0) return;
		const below = messagesContainer.scrollHeight - messagesContainer.scrollTop - messagesContainer.clientHeight;
		if (below - shrunk < 150) messagesContainer.scrollTop = messagesContainer.scrollHeight;
	});

	let isPermission = $derived(session.status === SessionStatus.NeedsAttention);
	let isWaitingInput = $derived(session.status === SessionStatus.WaitingForInput);

	let openTitle = $derived(
		sessionReturnKind(session) === 'native' ? 'Go to its terminal (O)'
		: session.openTarget === 'project' ? 'Open its project (O)'
		: 'Open its app (O)'
	);

	function subagentKey(subagent: SubagentInfo): string {
		return providerSessionKey(subagent.provider, subagent.id);
	}

	let mySubagents = $derived([
		// The Claude subagent endpoint is Claude-only and still keys its response
		// by the raw Claude session ID. Never consult it for another provider.
		...(providerOf(session) === 'claudeCode' ? ($visibleSubagentsBySession.get(providerSessionKey('claudeCode', session.id)) ?? []) : []),
		...($codexSubagentsByParent.get(sessionKeyOf(session)) ?? []).map((child): SubagentInfo => ({
			id: child.id,
			sessionId: child.id,
			provider: providerOf(child),
			agentType: child.agentRole || child.agentNickname || 'subagent',
				description: child.agentNickname || child.codexTitle || child.cursorTitle || child.aiTitle || child.summary || child.firstPrompt || child.agentRole || `${providerFilterLabel(providerOf(child))} subagent`,
			startedAt: child.startedAtMs ? new Date(child.startedAtMs).toISOString() : child.modified,
			completedAt: child.status === SessionStatus.Working ? null : child.modified,
			parentSessionId: session.id,
			status: child.status === SessionStatus.Working || child.status === SessionStatus.Connecting ? 'running' : 'completed'
		}))
	]);
	let hasSubagents = $derived(mySubagents.length > 0);
	let visibleCodexParentId = $derived($codexVisibleParentByChild.get(sessionKeyOf(session)) ?? null);
	let subagentsCollapsed = $state(false);

	// Subagent preview: when set, the conversation area renders a synthesized
	// transcript (prompt + result) for the clicked subagent instead of the
	// parent session's messages.
	//
	// State is keyed by the parent provider-scoped key in a module-level Svelte rune map so
	// that re-renders triggered by store updates (new JSONL events arriving)
	// do NOT reset the preview. Switching sessions naturally shows a fresh
	// (empty) preview because the key changes.
	let previewState = $derived(
		previewStateBySession.get(sessionKeyOf(session)) ?? {
			selection: null,
			transcript: null,
			loading: false,
			error: null,
		}
	);
	let previewedSubagent = $derived(previewState.selection);
	let previewTranscript = $derived(previewState.transcript);
	let previewLoading = $derived(previewState.loading);
	let previewError = $derived(previewState.error);
	// Conversation / Timeline switch (the horizontal timeline, from activity).
	const timelineView = new SessionTimelineView(() => session, () => activity, () => previewedSubagent !== null);
	// Prompt text by its time: the timeline's turn headings.
	let promptTexts = $derived.by(() => {
		const map = new Map<string, string>();
		for (const message of conversation?.messages ?? []) {
			if (message.messageType === 'User' && !map.has(message.timestamp)) map.set(message.timestamp, message.content);
		}
		return map;
	});

	async function openSubagentPreview(sa: SubagentInfo) {
		if (providerOf(sa) !== 'claudeCode' && sa.sessionId) {
			expandedSessionId.set(providerSessionKey(sa.provider, sa.sessionId));
			return;
		}
		const sid = sessionKeyOf(session);
		const rawParentSessionId = session.id;
		// The preview replaces the visible view (the Timeline tab hides while it
		// is open); the session's saved Conversation/Timeline choice stays.
		const initialState: PreviewState = {
			selection: sa,
			transcript: null,
			loading: true,
			error: null,
		};
		previewStateBySession.set(sid, initialState);

		if (!isTauri()) {
			previewStateBySession.set(sid, {
				...initialState,
				loading: false,
				error: 'Subagent preview is only available in the desktop app.',
			});
			return;
		}

		try {
			const tr = await getSubagentTranscript<SubagentTranscript>(rawParentSessionId, sa.id);
			// Guard: user may have switched to a different selection before
			// this resolved. Only commit if the selection is still this one.
			const current = previewStateBySession.get(sid);
			if (current?.selection && subagentKey(current.selection) === subagentKey(sa)) {
				previewStateBySession.set(sid, {
					...current,
					transcript: tr,
				});
			}
		} catch (err) {
			const current = previewStateBySession.get(sid);
			if (current?.selection && subagentKey(current.selection) === subagentKey(sa)) {
				previewStateBySession.set(sid, {
					...current,
					error: String(err),
				});
			}
		} finally {
			const current = previewStateBySession.get(sid);
			if (current?.selection && subagentKey(current.selection) === subagentKey(sa)) {
				previewStateBySession.set(sid, {
					...current,
					loading: false,
				});
			}
		}
	}

	function closeSubagentPreview() {
		const sid = sessionKeyOf(session);
		previewStateBySession.delete(sid);
	}

	async function handleClose() {
		await sw.clearBeforeClose(conversation?.messages.length ?? 0);
		onclose?.();
	}

	async function copySessionId() {
		try {
			await navigator.clipboard.writeText(session.id);
			idCopied = true;
			tooltipText = 'Copied!';
			setTimeout(() => { idCopied = false; tooltipText = ''; }, 1500);
		} catch { /* clipboard API may fail */ }
	}
</script>

<ConversationOverlay
	onclose={handleClose}
	{sideWidth}
	{sideDragging}
	bind:layout={overlayLayout}
	permission={isPermission}
	waiting={isWaitingInput}
>
	<!-- Header -->
	<header class="overlay-header" data-tauri-drag-region>
		<div class="header-left" data-tauri-drag-region>

			<div class="header-info">
				<div class="header-title">
					<ProviderBadge provider={session.provider} surface={session.surface} reportedSource={session.reportedSource} />
					<!-- svelte-ignore a11y_no_static_element_interactions -->
					<h2
						id="overlay-title"
						class="project-name"
						onmouseenter={() => tipEnter(session.id)}
						onmouseleave={tipLeave}
						onmousemove={tipMove}
					>{sessionDisplayTitle(session) || 'New Session'}</h2>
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
				</div>
				<div class="header-meta">
					{#if ended}
						<span class="status-label" style="color: var(--text-muted)">Ended</span>
					{:else if isStatusUncertain(session)}
						<span class="status-label" style="color: var(--text-muted)" title={uncertainStatusTitle(session)}>Unknown</span>
					{:else}
						<span class="status-label" style="color: {statusTextColor(getSessionStatusColor(session.status))}">{getSessionStatusLabel(session.status, session.pendingToolName)}</span>
					{/if}
					<span class="separator">·</span>
					<span class="session-name-badge">{session.repoRoot ? projectLabel(session.repoRoot) : session.sessionName}</span>
					<span class="separator">·</span>
					<ConversationMetadata {...target} total={conversation?.messages.length ?? 0} start={sw.startIndex} end={sw.endIndex} />
					{#if session.gitBranch}
						<span class="separator">·</span>
						<div class="git-info">
							<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
								<line x1="6" y1="3" x2="6" y2="15" />
								<circle cx="18" cy="6" r="3" />
								<circle cx="6" cy="18" r="3" />
								<path d="M18 9a9 9 0 0 1-9 9" />
							</svg>
							<span class="branch-name" title={session.gitBranch}>{session.gitBranch}</span>
						</div>
					{/if}
					{#if worktreeLabel(session.worktree, session.gitBranch)}
						<span class="separator">·</span>
						<span class="branch-name" title={`Worktree: ${session.projectPath}`}>worktree {worktreeLabel(session.worktree, session.gitBranch)}</span>
					{/if}
				</div>
			</div>
		</div>
		<div class="header-actions">
			{#if visibleCodexParentId}
				<button type="button" class="header-button" onclick={() => expandedSessionId.set(visibleCodexParentId)} title="Back to parent session" aria-label="Back to parent session">←</button>
			{/if}
			{#if !ended && canSessionAction(session, 'rename')}
				<button type="button" class="header-button" onclick={() => onrename?.()} title="Rename session" aria-label="Rename session">
					<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">
						<path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7" />
						<path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z" />
					</svg>
				</button>
			{/if}
			{#if !ended && canSessionAction(session, 'stop')}
				<button type="button" class="header-button" onclick={() => onstop?.()} title="Stop session" aria-label="Stop session">
					<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
						<rect x="6" y="6" width="12" height="12" rx="1" />
					</svg>
				</button>
			{/if}
			{#if !ended && canSessionAction(session, 'open')}
				<button type="button" class="header-button" onclick={() => onopen?.()} title={openTitle} aria-label={openTitle}>
					<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
						<polyline points="12 6 18 6 18 12" />
						<line x1="7" y1="17" x2="18" y2="6" />
					</svg>
				</button>
			{/if}
			<div class="header-divider"></div>
			<ConversationControls
				{...target} bind:showTools bind:showThinking
				onconversation={currentConversation.set} onclose={handleClose}
			/>
		</div>
	</header>
	<ConversationLoadBar {...target} />
	{#if ended}<EndedSessionNotice {session} onclose={handleClose} />{/if}
	{#key sessionKeyOf(session)}
		<ConversationFind
			messages={conversation?.messages ?? []}
			container={messagesContainer}
			{showTools}
			{showThinking}
			shownIn={toolPairing.callFor}
			bind:found
			onjump={jumpToMessage}
			disabled={timelineView.open || previewedSubagent !== null}
		/>
	{/key}

	{#if tooltipText}
		<div class="id-tooltip" style="left: {tooltipX}px; top: {tooltipY}px;">
			{tooltipText}
		</div>
	{/if}

	<!-- Conversation / Timeline -->
	<div class="preview-stack" id="session-preview-panel">
	<div
		class="conversation-area"
		class:timeline-hidden={timelineView.open}
		aria-hidden={timelineView.open ? 'true' : undefined}
		inert={timelineView.open}
		bind:this={messagesContainer}
		bind:clientHeight={areaHeight}
		onscroll={handleScroll}
	>
		{#if previewedSubagent}
			<div class="subagent-preview">
				<div class="subagent-preview-header">
					<div class="subagent-preview-title">
						{previewedSubagent.description || previewedSubagent.agentType}
					</div>
					<div class="subagent-preview-meta">
						<span class="subagent-type">{previewedSubagent.agentType}</span>
						<span class="subagent-sep">·</span>
						<span class="subagent-status" style="color: {statusTextColor(getSubagentStatusColor(previewedSubagent.status))}">
							{getSubagentStatusLabel(previewedSubagent.status)}
						</span>
						<span class="subagent-sep">·</span>
						<span class="subagent-time">{formatTimeSince(previewedSubagent.startedAt)}</span>
					</div>
				</div>
				{#if previewLoading}
					<div class="loading-state"><p>Loading subagent transcript...</p></div>
				{:else if previewError}
					<div class="empty-state"><p>{previewError}</p></div>
				{:else if previewTranscript}
					<div class="subagent-messages">
						<div class="subagent-msg subagent-msg-user">
							<div class="subagent-msg-role">Prompt</div>
							<pre class="subagent-msg-body">{previewTranscript.prompt || '(no prompt recorded)'}</pre>
						</div>
						{#if previewTranscript.result}
							<div class="subagent-msg subagent-msg-assistant">
								<div class="subagent-msg-role">Result</div>
								<pre class="subagent-msg-body">{previewTranscript.result}</pre>
							</div>
						{:else}
							<div class="subagent-msg subagent-msg-assistant pending">
								<div class="subagent-msg-role">Result</div>
								<p class="subagent-msg-pending">Still running — no result yet.</p>
							</div>
						{/if}
						{#if previewTranscript.totalTokens != null || previewTranscript.toolUses != null || previewTranscript.durationMs != null}
							<div class="subagent-stats">
								{#if previewTranscript.totalTokens != null}
									<span>{formatTokens(previewTranscript.totalTokens)} tokens</span>
								{/if}
								{#if previewTranscript.toolUses != null}
									<span class="subagent-sep">·</span>
									<span>{previewTranscript.toolUses} tool uses</span>
								{/if}
								{#if previewTranscript.durationMs != null}
									<span class="subagent-sep">·</span>
									<span>{formatDurationMs(previewTranscript.durationMs)}</span>
								{/if}
								{#if previewTranscript.agentId}
									<span class="subagent-sep">·</span>
									<span class="subagent-agent-id" title="Agent handle">{previewTranscript.agentId}</span>
								{/if}
							</div>
						{/if}
					</div>
				{/if}
			</div>
		{:else if !conversation && conversationsOff}
			<div class="empty-state">
				<div class="empty-icon">
					<svg width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5">
						<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
					</svg>
				</div>
				<p>Conversations are off for remote devices.</p>
				<p class="empty-hint">Turn on in desktop Settings → Remote access.</p>
			</div>
		{:else if !conversation && loadError}
			<div class="loading-state" role="alert">
				<p>Could not load conversation</p>
				<p>{loadError}</p>
				<button class="retry-conversation" onclick={onretry}>RETRY</button>
			</div>
		{:else if !conversation}
			<div class="loading-state">

				<p>Loading conversation...</p>
			</div>
		{:else if conversation.messages.length === 0}
			<div class="empty-state">
				<div class="empty-icon">
					<svg width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5">
						<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
					</svg>
				</div>
				<p>No messages yet</p>
				<p class="empty-hint">Send a message to start the conversation</p>
			</div>
		{:else}
			<div class="messages">
				{#if sw.startIndex > 0}
					<div class="load-more-indicator">
						{sw.startIndex} earlier messages
					</div>
				{/if}
				{#each visibleMessages as message, i (sw.startIndex + i)}
					{@const index = sw.startIndex + i}
					{#if isMessageVisible(message, showTools, showThinking) && !resultFoldedIn(toolPairing, index, sw.startIndex)}
						<div data-msg-index={index} in:messageIn={{ index: Math.min(i, 15) }}>
							{#if message.messageType === 'ToolUse' || message.messageType === 'ToolResult'}
								{@const resultIndex = toolPairing.resultFor.get(index)}
								{@const callId = message.messageType === 'ToolUse' ? toolUseIdOf(message) : null}
								<ToolCallRow
									{message}
									result={resultIndex !== undefined ? conversation.messages[resultIndex] : null}
									facts={callId ? callFacts.get(callId) : null}
									{projectPath}
									run={toolPairing.runStarts.get(index) ?? null}
									last={toolPairing.runEnds.has(index)}
									find={found?.index === index ? found.phrase : null}
								/>
							{:else}
								<MessageBubble {message} />
							{/if}
						</div>
					{/if}
				{/each}
			</div>
		{/if}
	</div>
	{#if timelineView.open}
		<div class="timeline-pane" role="tabpanel" aria-labelledby="session-tab-timeline">
			<SessionTimelineList events={timelineView.events} prompts={promptTexts} onInspect={(event) => timelineView.inspect(event)} />
		</div>
	{/if}
	</div>
	{#if !ended}<PendingRequestPanel {session} {projectPath} {onopen} />{/if}

	{#snippet sidebar()}
		<!-- Desktop: right column (navigation, tasks, and subagents) -->
		<div class="right-column nav-desktop">
			<button
				type="button"
				class="side-resizer"
				class:dragging={sideDragging}
				aria-label="Resize side panel"
				title="Drag to resize. Double-click to reset."
				onpointerdown={onSidePointerDown}
				onpointermove={onSidePointerMove}
				onpointerup={onSidePointerUp}
				onpointercancel={onSidePointerUp}
				ondblclick={onSideDblClick}
				onkeydown={onSideKeydown}
			></button>
			{#if timelineView.switchable}
				<!-- Conversation / Timeline switch: the column's first row, kept in
				     view while the panels below it scroll. -->
				<div class="view-switch-side">
					<SessionViewSwitch
						view={timelineView.view}
						messageCount={conversation?.messages.length ?? 0}
						eventCount={timelineView.callCount}
						errorCount={timelineView.errorCount}
						onselect={(view) => timelineView.select(view)}
					/>
				</div>
			{/if}
			{#if timelineView.open}
				<!-- The timeline's event inspector takes the Navigation slot. -->
				<div class="nav-map-side inspector-side">
					<TimelineEventInspector event={timelineView.inspected} model={timelineView.model} bind:tab={timelineView.inspectorTab} />
				</div>
			{:else}
			<!-- Navigation panel -->
			<div class="nav-map-side" class:collapsed={navCollapsed} in:flyInX|global={{ index: 0 }}>
				<button
					type="button"
					class="panel-header"
					onclick={() => navCollapsed = !navCollapsed}
					aria-expanded={!navCollapsed}
				>
					<span class="chevron-mark" class:closed={navCollapsed} aria-hidden="true"><Icon name="chevron" size={11} /></span>
					<span class="panel-title">Navigation</span>
					<span class="panel-count">{navItemCount}</span>
				</button>
				{#if !navCollapsed}
					<div class="panel-body">
						<MessageNavMap {conversation} {projectPath} scrollContainer={messagesContainer} bind:showTools bind:showThinking {onExpandToIndex} hideHeader />
					</div>
				{/if}
			</div>
			{/if}

			<!-- TODOs panel (only when the session has tasks) -->
			<TodoPanel
				{session}
				collapsed={tasksCollapsed}
				onToggle={() => (tasksCollapsed = !tasksCollapsed)}
				transitionIndex={1}

			/>

			<!-- Subagents panel (native provider subagents) -->
			{#if hasSubagents}
				<div class="subagents-side-panel" class:collapsed={subagentsCollapsed}>
					<button
						type="button"
						class="panel-header"
						onclick={() => subagentsCollapsed = !subagentsCollapsed}
						aria-expanded={!subagentsCollapsed}
					>
						<span class="chevron-mark" class:closed={subagentsCollapsed} aria-hidden="true"><Icon name="chevron" size={11} /></span>
						<span class="panel-title">Subagents</span>
						<span class="panel-count">{mySubagents.length}</span>
					</button>
					{#if !subagentsCollapsed}
						{#if previewedSubagent}
							<button class="back-to-pm" onclick={closeSubagentPreview}>← Back to conversation</button>
						{/if}
						<div class="subagents-list">
							{#each mySubagents as sa (subagentKey(sa))}
								<button
									type="button"
									class="subagent-row"
									class:active={previewedSubagent ? subagentKey(previewedSubagent) === subagentKey(sa) : false}
									onclick={() => openSubagentPreview(sa)}
									title={sa.description || sa.agentType}
								>
									<span class="subagent-row-title">
										{sa.description || sa.agentType}
									</span>
									<span class="subagent-row-meta">
										<span class="subagent-type">{sa.agentType}</span>
										<span class="subagent-sep">·</span>
										<span class="subagent-status" style="color: {statusTextColor(getSubagentStatusColor(sa.status))}">
											{getSubagentStatusLabel(sa.status)}
										</span>
										<span class="subagent-sep">·</span>
										<span class="subagent-time">{formatTimeSince(sa.startedAt)}</span>
									</span>
								</button>
							{/each}
						</div>
					{/if}
				</div>
			{/if}

			<!-- Activity timeline (only when the session has one) -->
			<ActivityPanel
				{activity}
				collapsed={activityCollapsed}
				onToggle={() => (activityCollapsed = !activityCollapsed)}
				transitionIndex={2}
			/>
		</div>
	{/snippet}

	{#snippet mobileNav()}
		<MessageNavMap {conversation} {projectPath} scrollContainer={messagesContainer} bind:showTools bind:showThinking {onExpandToIndex} />
	{/snippet}
</ConversationOverlay>

<style>
	.retry-conversation { padding: 8px 12px; border: 1px solid var(--border-default); border-radius: var(--radius-sm); background: var(--bg-elevated); color: var(--text-primary); font: 11px var(--font-mono); cursor: pointer; }

	/* Right column: navigation, tasks, and subagents */
	.right-column.nav-desktop {
		position: absolute;
		top: 0;
		right: 0;
		z-index: 3;
		width: var(--overlay-side-width, 320px);
		height: 100%;
		display: flex;
		flex-direction: column;
		gap: 0;
		background: var(--bg-card);
		border-left: 1px solid var(--border-default);
		pointer-events: auto;
		overflow-y: auto;
		opacity: 1;
		transition: opacity 280ms cubic-bezier(0.16, 1, 0.3, 1);
	}

	.side-resizer {
		position: absolute;
		top: 0;
		bottom: 0;
		left: -3px;
		z-index: 4;
		width: 7px;
		padding: 0;
		border: 0;
		background: transparent;
		cursor: col-resize;
	}
	.side-resizer::before {
		content: '';
		position: absolute;
		top: 0;
		bottom: 0;
		left: 3px;
		width: 1px;
		background: transparent;
	}
	.side-resizer:hover::before,
	.side-resizer:focus-visible::before,
	.side-resizer.dragging::before {
		background: var(--text-primary);
	}

	/* Conversation / Timeline switch: first row of the column, sticky so it
	   stays in view when the column scrolls. */
	.view-switch-side {
		position: sticky;
		top: 0;
		z-index: 2;
		flex-shrink: 0;
		padding: var(--space-sm) var(--space-lg);
		background: var(--bg-card);
		border-bottom: 1px solid var(--border-muted);
	}

	/* Navigation panel card style */
	.nav-map-side {
		background: var(--bg-card);
		border: 0;
		display: flex;
		flex-direction: column;
		flex-shrink: 0;
	}

	/* Nav panel takes remaining height when not collapsed */
	.nav-map-side {
		flex: 1;
		min-height: 0;
		overflow: hidden;
	}

	.nav-map-side.collapsed {
		flex: none;
	}

	.nav-map-side .panel-body {
		flex: 1;
		min-height: 0;
		overflow: hidden;
		display: flex;
		flex-direction: column;
	}

	/* Collapsible panel header (shared) */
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



	.panel-title {
		font-family: var(--font-pixel);
		font-size: 12px;
		text-transform: uppercase;
		letter-spacing: 0.1em;
		color: var(--text-secondary);
		flex: 1;
	}

	.panel-count {
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
	}

	/* Collapsed panel: no bottom border on header since there's nothing below */
	.nav-map-side.collapsed .panel-header,
	.subagents-side-panel.collapsed .panel-header {
		border-bottom: none;
	}

	.back-to-pm {
		display: block;
		width: 100%;
		background: none;
		border: none;
		border-bottom: 1px solid var(--border-muted);
		padding: var(--space-sm) var(--space-lg);
		text-align: left;
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		cursor: pointer;
		transition: color var(--transition-fast);
	}

	.back-to-pm:hover {
		color: var(--text-primary, #fff);
	}

	/* Header */
	/* The buttons keep their width; the title and the meta line give way
	   (the close button was pushed out of sight at the default 900 px
	   window with the side panel open). */
	.overlay-header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-md);
		padding: var(--space-lg) var(--space-xl);
		border-bottom: 1px solid var(--border-default);
	}

	.header-left {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		flex: 1;
		min-width: 0;
	}

	.header-info {
		display: flex;
		flex-direction: column;
		gap: 4px;
		min-width: 0;
	}

	.header-title {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		min-width: 0;
	}

	.header-title > :global(.provider-stack) {
		flex-shrink: 0;
	}

	/* Meta items wrap to a second line rather than break inside. */
	.header-meta > :global(*) {
		white-space: nowrap;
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

	.header-title:hover .copy-id-btn {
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

	.project-name {
		font-family: var(--font-sans);
		font-size: 16px;
		font-weight: 600;
		color: var(--text-primary);
		margin: 0;
		letter-spacing: -0.005em;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		max-width: 640px;
	}

	.session-name-badge {
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-secondary);
		text-transform: none;
		letter-spacing: 0;
	}

	.subagents-side-panel {
		background: var(--bg-card);
		border: 0;
		border-top: 1px solid var(--border-default);
		display: flex;
		flex-direction: column;
		flex-shrink: 0;
	}

	.subagents-side-panel .subagents-list {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: var(--space-sm) 0;
	}

	.subagent-row {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 6px var(--space-md);
		background: transparent;
		border: none;
		border-left: 2px solid transparent;
		color: var(--text-primary);
		text-align: left;
		font-family: var(--font-mono);
		font-size: 12px;
		cursor: pointer;
		transition: all 0.15s ease;
		width: 100%;
	}

	.subagent-row:hover {
		background: color-mix(in srgb, var(--text-muted) 6%, transparent);
		border-left-color: var(--border-muted);
	}

	.subagent-row.active {
		border-left-color: var(--accent-purple, #b98cff);
		background: color-mix(in srgb, var(--accent-purple, #b98cff) 10%, transparent);
	}

	.subagent-row-title {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--text-primary);
	}

	.subagent-row-meta {
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: 10px;
		color: var(--text-muted);
	}

	.subagent-type {
		color: var(--status-working-text);
		text-transform: uppercase;
		letter-spacing: 0.1em;
	}

	.subagent-status {
		text-transform: uppercase;
		letter-spacing: 0.1em;
		font-weight: 500;
	}

	.subagent-time {
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.subagent-sep {
		color: var(--text-muted);
		opacity: 0.5;
	}

	.subagent-preview {
		display: flex;
		flex-direction: column;
		gap: var(--space-lg);
		padding: var(--space-lg);
	}

	.subagent-preview-header {
		border-left: 2px solid var(--accent-purple, #b98cff);
		padding-left: var(--space-md);
		display: flex;
		flex-direction: column;
		gap: 4px;
	}

	.subagent-preview-title {
		font-family: var(--font-pixel);
		font-size: 18px;
		text-transform: uppercase;
		letter-spacing: 0.08em;
		color: var(--text-primary);
	}

	.subagent-preview-meta {
		display: flex;
		align-items: center;
		gap: 6px;
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
	}

	.subagent-messages {
		display: flex;
		flex-direction: column;
		gap: var(--space-md);
	}

	.subagent-msg {
		background: var(--bg-card);
		border: 1px solid var(--border-default);
		padding: var(--space-md);
		display: flex;
		flex-direction: column;
		gap: 8px;
	}

	.subagent-msg-assistant {
		border-left: 2px solid var(--accent-purple, #b98cff);
	}

	.subagent-msg-user {
		border-left: 2px solid var(--text-muted);
	}

	.subagent-msg-role {
		font-family: var(--font-mono);
		font-size: 10px;
		text-transform: uppercase;
		letter-spacing: 0.15em;
		color: var(--text-muted);
	}

	.subagent-msg-body {
		margin: 0;
		font-family: var(--font-mono);
		font-size: 12px;
		line-height: 1.55;
		color: var(--text-primary);
		white-space: pre-wrap;
		word-break: break-word;
	}

	.subagent-msg-pending {
		margin: 0;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		font-style: italic;
	}

	.subagent-stats {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		padding: var(--space-sm) var(--space-md);
		background: var(--bg-elevated);
		border: 1px solid var(--border-default);
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.subagent-agent-id {
		color: var(--status-working-text);
	}

	.git-info {
		display: flex;
		align-items: center;
		gap: 6px;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		min-width: 0;
	}

	.branch-name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		max-width: 200px;
		text-transform: none;
		letter-spacing: 0;
	}

	.header-meta {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 2px var(--space-sm);
		min-width: 0;
		font-family: var(--font-mono);
		font-size: 12px;
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.status-label {
		font-weight: 500;
	}

	.separator {
		color: var(--text-muted);
	}

	.header-actions {
		display: flex;
		align-items: center;
		gap: var(--space-xs);
		flex-shrink: 0;
	}

	.header-button {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 32px;
		height: 32px;
		color: var(--text-muted);
		transition: color var(--transition-fast);
	}

	.header-button:hover {
		color: var(--text-primary);
	}

	.header-divider {
		width: 1px;
		height: 16px;
		background: var(--border-default);
		margin: 0 var(--space-sm);
	}

	.conversation-area {
		flex: 1;
		overflow-y: auto;
		padding: var(--space-xl);
	}

	/* Conversation and timeline share the area under the header. The hidden
	   conversation keeps its scroll position. */
	.preview-stack {
		position: relative;
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
	}

	.conversation-area.timeline-hidden {
		visibility: hidden;
	}

	.timeline-pane {
		position: absolute;
		inset: 0;
		overflow: hidden;
	}

	.messages {
		display: flex;
		flex-direction: column;
	}

	.load-more-indicator {
		text-align: center;
		padding: var(--space-md) 0;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
		opacity: 0.6;
	}

	.loading-state,
	.empty-state {
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		height: 100%;
		gap: var(--space-md);
		color: var(--text-muted);
	}



	.empty-icon {
		opacity: 0.3;
		margin-bottom: var(--space-sm);
	}

	.empty-hint {
		font-family: var(--font-mono);
		font-size: 13px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	/* ── Mobile Responsive ─────────────────────────────────────── */
	@media (max-width: 768px) {
		.side-resizer { display: none; }
		/* Hide the desktop right column on mobile */
		.right-column.nav-desktop {
			display: none;
		}

		.overlay-header {
			padding: var(--space-md) var(--space-md);
			gap: var(--space-sm);
		}

		.header-left {
			min-width: 0;
			flex: 1;
		}

		.project-name {
			font-size: 13px;
			max-width: none;
		}

		.header-meta {
			flex-wrap: wrap;
			font-size: 11px;
			gap: var(--space-xs);
		}

		.header-actions {
			flex-shrink: 0;
		}

		.header-divider {
			display: none;
		}

		.header-button {
			width: 28px;
			height: 28px;
		}

		.conversation-area {
			padding: var(--space-md);
			padding-bottom: 72px; /* Space for FAB */
		}
	}
</style>
