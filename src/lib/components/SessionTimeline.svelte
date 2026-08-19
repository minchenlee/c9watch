<script lang="ts">
	import { onDestroy, tick, untrack } from 'svelte';
	import type { Conversation, Session, SessionTimeline, TimelineCategory, TimelineEvent, TimelineStatus } from '$lib/types';
	import type { SubagentInfo } from '$lib/stores/subagents';
	import { SessionStatus } from '$lib/types';
	import { getSessionTimeline } from '$lib/api';
	import { formatDurationMs } from '$lib/time-utils';
	import {
		TIMELINE_CATEGORIES,
		TIMELINE_TRACKS,
		buildTimelineScale,
		formatTimelineTime,
		inspectTimelineEvent,
		layoutTimelineTracks,
		timelineFromConversation,
		xForTimestamp,
		timestampAtX,
		type InspectorTabId,
		type JsonRow,
		type TimelineInspectorModel
	} from '$lib/timeline';

	interface Props {
		session: Session;
		conversation: Conversation | null;
		subagents?: SubagentInfo[];
		workers?: Session[];
		onOpenConversation?: (index: number) => void;
		onTimelineStats?: (stats: { eventCount: number; errorCount: number }) => void;
	}

	let {
		session,
		conversation,
		subagents = [],
		workers = [],
		onOpenConversation,
		onTimelineStats
	}: Props = $props();

	let timeline = $state<SessionTimeline | null>(null);
	let loading = $state(true);
	let loadError = $state<string | null>(null);
	let degradedReason = $state<string | null>(null);
	let requestVersion = 0;

	let selectedCategories = $state<TimelineCategory[]>([...TIMELINE_CATEGORIES]);
	let errorsOnly = $state(false);
	let searchQuery = $state('');
	let actorFilter = $state('all');
	let selectedEventId = $state<string | null>(null);
	let playheadX = $state(0);
	let followLive = $state(untrack(() => session.status === SessionStatus.Working));
	let followSessionId = $state(untrack(() => session.id));
	let isPlaying = $state(false);
	let playbackSpeed = $state(4);
	let zoomLevel = $state(1);
	let filterPanelOpen = $state(false);
	let inspectorOpen = $state(false);
	let inspectorTab = $state<InspectorTabId>('summary');
	let timelineScroll = $state<HTMLDivElement>();
	let timelineSurface = $state<HTMLDivElement>();
	let canScrollLeft = $state(false);
	let canScrollRight = $state(false);
	let animationFrame: number | null = null;
	let lastFrameAt = 0;
	let seeking = false;
	let zoomAnchor: { time: number; offset: number } | null = null;
	let playheadReady = false;

	async function loadTimeline(sessionId: string, conversationSnapshot: Conversation | null) {
		const version = ++requestVersion;
		if (!timeline || timeline.sessionId !== sessionId) loading = true;
		loadError = null;
		degradedReason = null;
		try {
			const next = await getSessionTimeline(sessionId);
			if (version !== requestVersion) return;
			timeline = next;
		} catch (error) {
			if (version !== requestVersion) return;
			if (conversationSnapshot) {
				timeline = timelineFromConversation(sessionId, conversationSnapshot);
				degradedReason = 'Structured events are unavailable for this session. Showing a partial timeline derived from the conversation.';
			} else {
				loadError = error instanceof Error ? error.message : String(error);
			}
		} finally {
			if (version === requestVersion) {
				loading = false;
				if (followLive) scheduleTimelineReveal(scale.width, 0.8);
			}
		}
	}

	$effect(() => {
		const sessionId = session.id;
		const conversationSnapshot = conversation;
		const messageCount = conversationSnapshot?.messages.length ?? 0;
		void messageCount;
		untrack(() => void loadTimeline(sessionId, conversationSnapshot));
	});

	let events = $derived.by(() => {
		const recorded = timeline?.events.map((event) => ({ ...event })) ?? [];
		const knownAgentText = recorded
			.filter((event) => event.category === 'agent')
			.map((event) => `${event.title} ${event.detail}`.toLowerCase())
			.join('\n');
		const runtimeEvents: TimelineEvent[] = [];

		for (const subagent of subagents) {
			const description = subagent.description || subagent.agentType || 'Subagent';
			if (knownAgentText.includes(description.toLowerCase()) || knownAgentText.includes(subagent.id.toLowerCase())) continue;
			runtimeEvents.push({
				id: `runtime-subagent-${subagent.id}`,
				sequence: recorded.length + runtimeEvents.length,
				timestamp: subagent.startedAt,
				endTimestamp: subagent.completedAt ?? undefined,
				category: 'agent',
				eventType: 'agent_lifecycle',
				title: description,
				detail: `${subagent.agentType} subagent`,
				actorId: subagent.id,
				actorLabel: subagent.agentType || 'Subagent',
				status: subagent.status === 'running' ? 'running' : 'success',
				inferred: false
			});
		}

		for (const worker of workers) {
			const title = worker.customTitle || worker.summary || worker.sessionName || 'Worker';
			if (knownAgentText.includes(title.toLowerCase()) || knownAgentText.includes(worker.id.toLowerCase())) continue;
			const timestamp = worker.startedAtMs ? new Date(worker.startedAtMs).toISOString() : worker.modified;
			runtimeEvents.push({
				id: `runtime-worker-${worker.id}`,
				sequence: recorded.length + runtimeEvents.length,
				timestamp,
				endTimestamp: worker.status === SessionStatus.Working ? undefined : worker.modified,
				category: 'agent',
				eventType: 'worker_lifecycle',
				title,
				detail: worker.firstPrompt || 'c9watch worker session',
				actorId: worker.id,
				actorLabel: 'Worker',
				status: worker.status === SessionStatus.Working ? 'running' : 'success',
				inferred: false
			});
		}

		return [...recorded, ...runtimeEvents]
			.filter((event) => Number.isFinite(Date.parse(event.timestamp)))
			.sort((left, right) => Date.parse(left.timestamp) - Date.parse(right.timestamp) || left.sequence - right.sequence);
	});

	let actors = $derived.by(() => {
		const map = new Map<string, string>();
		for (const event of events) map.set(event.actorId, event.actorLabel);
		return Array.from(map, ([id, label]) => ({ id, label }));
	});

	let filteredEvents = $derived.by(() => {
		const query = searchQuery.trim().toLowerCase();
		return events.filter((event) => {
			if (!selectedCategories.includes(event.category)) return false;
			if (errorsOnly && event.status !== 'error' && event.status !== 'attention') return false;
			if (actorFilter !== 'all' && event.actorId !== actorFilter) return false;
			if (!query) return true;
			return [
				event.title,
				event.detail,
				event.actorLabel,
				event.toolName ?? '',
				event.command ?? '',
				...(event.files ?? [])
			].some((value) => value.toLowerCase().includes(query));
		});
	});

	let scale = $derived(buildTimelineScale(events, Math.min(2600, Math.max(820, events.length * 62 + 360)) * zoomLevel));
	let tracks = $derived(layoutTimelineTracks(filteredEvents, scale, selectedCategories, zoomLevel));
	let totalTrackHeight = $derived(tracks.reduce((total, track) => total + track.height, 0));
	let isOverview = $derived(selectedCategories.length === TIMELINE_CATEGORIES.length);
	let showActorFilter = $derived(actors.length > 2);
	let isLiveSession = $derived(session.status === SessionStatus.Working);
	let clipLabelScale = $derived(0.82 + zoomLevel * 0.22);
	let activeFilterCount = $derived(
		(isOverview ? 0 : errorsOnly ? 1 : selectedCategories.length) + (actorFilter === 'all' ? 0 : 1)
	);
	let playheadTime = $derived(timestampAtX(playheadX, scale));
	let inspectedEvent = $derived.by(() => {
		const selected = events.find((event) => event.id === selectedEventId);
		if (selected) return selected;
		for (let index = events.length - 1; index >= 0; index -= 1) {
			if (xForTimestamp(events[index].timestamp, scale) <= playheadX + 1) return events[index];
		}
		return events[0] ?? null;
	});
	let inspected = $derived(inspectedEvent ? inspectTimelineEvent(inspectedEvent, timeline?.source) : null);
	let activeInspectorTab = $derived.by((): InspectorTabId => {
		if (!inspected) return 'summary';
		return inspected.tabs.includes(inspectorTab) ? inspectorTab : 'summary';
	});

	$effect(() => {
		const id = inspectedEvent?.id;
		void id;
		inspectorTab = 'summary';
	});

	$effect(() => {
		if (session.id !== followSessionId) {
			followSessionId = session.id;
			followLive = session.status === SessionStatus.Working;
			zoomLevel = 1;
			playheadReady = false;
		} else if (session.status !== SessionStatus.Working) {
			followLive = false;
		}
	});

	$effect(() => {
		onTimelineStats?.({
			eventCount: events.length,
			errorCount: events.filter((event) => event.status === 'error' || event.status === 'attention').length
		});
	});

	$effect(() => {
		const scroller = timelineScroll;
		const anchor = zoomAnchor;
		void scale.width;
		if (!scroller || !anchor) return;
		zoomAnchor = null;
		const x = xForTimestamp(anchor.time, scale);
		scroller.scrollLeft = Math.max(0, x - anchor.offset);
	});

	$effect(() => {
		const end = scale.width;
		const scroller = timelineScroll;
		const eventCount = events.length;
		void eventCount;
		if (!playheadReady && end > 0 && eventCount > 0) {
			playheadX = end;
			playheadReady = true;
		} else if ((followLive && playheadX !== end) || playheadX > end) {
			playheadX = end;
		}
		if (followLive && scroller) scheduleTimelineReveal(end, 0.8);
	});

	$effect(() => {
		const scroller = timelineScroll;
		const contentWidth = scale.width;
		const visibleTracks = tracks.length;
		void contentWidth;
		void visibleTracks;
		if (scroller) tick().then(updateScrollCues);
	});

	$effect(() => {
		const scroller = timelineScroll;
		if (!scroller) return;
		const handler = (event: WheelEvent) => onCanvasWheel(event);
		scroller.addEventListener('wheel', handler, { passive: false });
		return () => scroller.removeEventListener('wheel', handler);
	});

	function resetOverview() {
		selectedCategories = [...TIMELINE_CATEGORIES];
		errorsOnly = false;
	}

	function toggleCategory(category: TimelineCategory) {
		if (selectedCategories.includes(category)) {
			if (selectedCategories.length === 1) return;
			selectedCategories = selectedCategories.filter((item) => item !== category);
			return;
		}
		selectedCategories = [...selectedCategories, category];
	}

	function showErrorsOnly() {
		errorsOnly = !errorsOnly;
	}

	function clearFilters() {
		resetOverview();
		searchQuery = '';
		actorFilter = 'all';
	}

	function updateScrollCues() {
		if (!timelineScroll) return;
		const maxScroll = Math.max(0, timelineScroll.scrollWidth - timelineScroll.clientWidth);
		canScrollLeft = timelineScroll.scrollLeft > 4;
		canScrollRight = timelineScroll.scrollLeft < maxScroll - 4;
	}

	function revealTimelinePosition(x: number, align = 0.5) {
		const scroller = timelineScroll;
		if (!scroller) return;
		const leftEdge = scroller.scrollLeft + 28;
		const rightEdge = scroller.scrollLeft + scroller.clientWidth - 28;
		if (x >= leftEdge && x <= rightEdge) return;
		const target = Math.max(0, x - scroller.clientWidth * align);
		const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
		scroller.scrollTo({ left: target, behavior: reduceMotion ? 'auto' : 'smooth' });
	}

	function scheduleTimelineReveal(x: number, align = 0.5) {
		void tick().then(() => requestAnimationFrame(() => requestAnimationFrame(() => revealTimelinePosition(x, align))));
	}

	function selectEvent(event: TimelineEvent) {
		selectedEventId = event.id;
		playheadX = xForTimestamp(event.timestamp, scale);
		followLive = false;
		inspectorOpen = true;
		stopPlayback();
		scheduleTimelineReveal(playheadX);
	}

	function stopPlayback() {
		isPlaying = false;
		lastFrameAt = 0;
		if (animationFrame !== null) cancelAnimationFrame(animationFrame);
		animationFrame = null;
	}

	function playbackFrame(now: number) {
		if (!isPlaying) return;
		if (!lastFrameAt) lastFrameAt = now;
		const elapsed = now - lastFrameAt;
		lastFrameAt = now;
		const pxPerMs = scale.width / scale.effectiveDurationMs;
		playheadX = Math.min(scale.width, playheadX + elapsed * playbackSpeed * pxPerMs);
		if (playheadX >= scale.width) {
			stopPlayback();
			return;
		}
		animationFrame = requestAnimationFrame(playbackFrame);
	}

	function togglePlayback() {
		if (isPlaying) {
			stopPlayback();
			return;
		}
		if (playheadX >= scale.width - 1) playheadX = 0;
		followLive = false;
		isPlaying = true;
		lastFrameAt = 0;
		animationFrame = requestAnimationFrame(playbackFrame);
	}

	function jumpLive() {
		if (session.status !== SessionStatus.Working) return;
		stopPlayback();
		playheadX = scale.width;
		followLive = true;
		selectedEventId = null;
		scheduleTimelineReveal(scale.width, 0.8);
	}

	function scrub(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		playheadX = Number(input.value);
		followLive = session.status === SessionStatus.Working && playheadX >= scale.width - 1;
		selectedEventId = null;
		stopPlayback();
		revealTimelinePosition(playheadX);
	}

	function canvasXFromPointer(event: PointerEvent): number {
		const surface = timelineSurface;
		if (!surface) return playheadX;
		return event.clientX - surface.getBoundingClientRect().left;
	}

	function seekCanvas(event: PointerEvent) {
		playheadX = Math.max(0, Math.min(scale.width, canvasXFromPointer(event)));
		followLive = false;
		selectedEventId = null;
		stopPlayback();
	}

	function onCanvasPointerDown(event: PointerEvent) {
		if ((event.target as HTMLElement | null)?.closest('.event-clip')) return;
		seeking = true;
		(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
		seekCanvas(event);
	}

	function onCanvasPointerMove(event: PointerEvent) {
		if (!seeking) return;
		seekCanvas(event);
	}

	function onCanvasPointerUp() {
		seeking = false;
	}

	function onCanvasWheel(event: WheelEvent) {
		const pinch = event.ctrlKey || event.metaKey;
		const vertical = Math.abs(event.deltaY) >= Math.abs(event.deltaX);
		if (!pinch && (!vertical || event.shiftKey)) return;
		event.preventDefault();
		const scroller = timelineScroll;
		if (!scroller) return;
		const offset = event.clientX - scroller.getBoundingClientRect().left;
		const time = timestampAtX(scroller.scrollLeft + offset, scale);
		const next = Math.min(8, Math.max(0.5, zoomLevel * Math.exp(-event.deltaY * 0.0018)));
		if (Math.abs(next - zoomLevel) < 0.001) return;
		zoomAnchor = { time, offset };
		zoomLevel = next;
	}

	function handleTimelineKeydown(event: KeyboardEvent) {
		if (event.key === ' ' || event.code === 'Space') {
			const target = event.target as HTMLElement | null;
			if (target && (target.closest('input, textarea, select') || target.isContentEditable)) return;
			event.preventDefault();
			event.stopPropagation();
			togglePlayback();
			return;
		}
		if (event.key !== 'Escape') return;
		if (filterPanelOpen) {
			event.preventDefault();
			event.stopPropagation();
			filterPanelOpen = false;
			return;
		}
		if (inspectorOpen) {
			event.preventDefault();
			event.stopPropagation();
			inspectorOpen = false;
		}
	}

	function statusLabel(status: TimelineStatus): string {
		return status === 'neutral' ? 'Recorded' : status.charAt(0).toUpperCase() + status.slice(1);
	}

	function openInspectedConversation() {
		const index = inspectedEvent?.conversationIndex;
		if (index != null) onOpenConversation?.(index);
	}

	function selectInspectorTab(tab: InspectorTabId) {
		inspectorTab = tab;
	}

	function inspectorHeading(event: TimelineEvent, kindLabel: string): string {
		return `${kindLabel} · ${event.sequence + 1}`;
	}

	onDestroy(() => {
		requestVersion += 1;
		stopPlayback();
	});
</script>

<svelte:window onkeydown={handleTimelineKeydown} />

{#snippet structuredBlock(tree: JsonRow[] | null, text: string)}
	{#if tree}
		<div class="json-tree">
			{#each tree as row}
				<div class="json-row" style="padding-left: {row.depth * 12}px">
					{#if row.key}<span class="json-key">{row.key}</span>{/if}
					<span class={`json-${row.kind}`}>{row.value}</span>
				</div>
			{/each}
		</div>
	{:else}
		<pre>{text}</pre>
	{/if}
{/snippet}

{#snippet timingBlock(model: TimelineInspectorModel)}
	<dl>
		<div><dt>Started</dt><dd>{model.startedLabel}</dd></div>
		<div><dt>Duration</dt><dd>{model.durationMs != null ? formatDurationMs(model.durationMs) : inspectedEvent?.status === 'running' ? 'In progress' : '—'}</dd></div>
		<div><dt>Source</dt><dd>{model.timingSource}</dd></div>
	</dl>
{/snippet}

<div class="timeline-shell" aria-busy={loading}>
	<div class="timeline-toolbar">
		<div
			id="timeline-category-filters"
			class="quick-filters"
			class:mobile-open={filterPanelOpen}
			role="group"
			aria-label="Timeline event filters"
		>
			<button type="button" class:active={isOverview} aria-pressed={isOverview} onclick={resetOverview}>All</button>
			{#each TIMELINE_TRACKS.filter((track) => track.category !== 'attention') as track}
				<button
					type="button"
					class:active={selectedCategories.includes(track.category)}
					aria-pressed={selectedCategories.includes(track.category)}
					onclick={() => toggleCategory(track.category)}
				>{track.shortLabel}</button>
			{/each}
			<button type="button" class:error-active={errorsOnly} aria-pressed={errorsOnly} onclick={showErrorsOnly}>Errors</button>
			{#if showActorFilter}
			<label class="actor-filter mobile-actor-filter">
				<span>Actor</span>
				<select bind:value={actorFilter} aria-label="Filter timeline by actor">
					<option value="all">All actors</option>
					{#each actors as actor}
						<option value={actor.id}>{actor.label}</option>
					{/each}
				</select>
			</label>
			{/if}
		</div>
		<div class="timeline-search-group">
			<label class="search-field">
				<span class="sr-only">Search timeline events</span>
				<svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="8"/><path d="m21 21-4.35-4.35"/></svg>
				<input bind:value={searchQuery} type="search" placeholder="Search events, commands, files…" />
			</label>
			{#if showActorFilter}
			<label class="actor-filter desktop-actor-filter">
				<span class="sr-only">Filter by actor</span>
				<select bind:value={actorFilter} aria-label="Filter timeline by actor">
					<option value="all">All actors</option>
					{#each actors as actor}
						<option value={actor.id}>{actor.label}</option>
					{/each}
				</select>
			</label>
			{/if}
			<button
				type="button"
				class="mobile-filter-toggle"
				class:active={filterPanelOpen || activeFilterCount > 0}
				aria-expanded={filterPanelOpen}
				aria-controls="timeline-category-filters"
				onclick={() => filterPanelOpen = !filterPanelOpen}
			>
				Filters
				{#if activeFilterCount > 0}<span>{activeFilterCount}</span>{/if}
			</button>
		</div>
	</div>

	{#if degradedReason}
		<div class="coverage-notice" role="status">
			<details>
				<summary>
					<span>Partial coverage</span>
					<small>Conversation-derived</small>
					<em>Details</em>
				</summary>
				<p>{degradedReason}</p>
			</details>
		</div>
	{/if}

	{#if loading && !timeline}
		<div class="timeline-loading" aria-label="Building timeline">
			<div class="loading-copy">Building timeline from recorded session events…</div>
			{#each Array(5) as _}
				<div class="skeleton-track"><span></span><i></i><i></i><i></i></div>
			{/each}
		</div>
	{:else if loadError}
		<div class="timeline-state" role="alert">
			<div class="state-mark">!</div>
			<h3>Timeline could not read this session</h3>
			<p>{loadError}</p>
			<button type="button" onclick={() => loadTimeline(session.id, conversation)}>Retry timeline</button>
		</div>
	{:else if events.length === 0}
		<div class="timeline-state">
			<div class="state-mark">◇</div>
			<h3>No recorded actions yet</h3>
			<p>Commands, file operations, and agent activity will appear here as the session runs.</p>
		</div>
	{:else}
		<div class="timeline-workspace">
			<section class="timeline-main" aria-label="Session activity timeline">
				<div class="sr-only" role="status" aria-live="polite">
					{filteredEvents.length} of {events.length} timeline events visible.
				</div>
				{#if filteredEvents.length === 0}
					<div class="no-filter-results" role="status">
						<span>No events match the current filters.</span>
						<button type="button" onclick={clearFilters}>Clear filters</button>
					</div>
				{/if}
				<div class="timeline-chart" style={`--tracks-height: ${totalTrackHeight}px`}>
					<div class="track-labels" aria-hidden="true">
						<div class="ruler-label"><span>{filteredEvents.length}/{events.length}</span><small>events</small></div>
						{#each tracks as track}
							<div class="track-label" class:active-track={inspectedEvent?.category === track.category} style={`height:${track.height}px`}>
								<span class={`track-dot ${track.category}`}></span>
								<strong><span class="track-label-full">{track.label}</span><span class="track-label-short">{track.shortLabel}</span></strong>
								<small>{track.events.length}</small>
							</div>
						{/each}
					</div>
					<div class="timeline-scroll-frame" class:can-scroll-left={canScrollLeft} class:can-scroll-right={canScrollRight}>
						<div
							class="timeline-scroll"
							bind:this={timelineScroll}
							onscroll={updateScrollCues}
							aria-label="Timeline canvas. Scroll horizontally to view all events."
						>
							<!-- svelte-ignore a11y_no_static_element_interactions -->
							<div
								class="timeline-surface"
								style={`width:${scale.width}px`}
								bind:this={timelineSurface}
								onpointerdown={onCanvasPointerDown}
								onpointermove={onCanvasPointerMove}
								onpointerup={onCanvasPointerUp}
								onpointercancel={onCanvasPointerUp}
							>
							<div class="time-ruler">
								{#each scale.ticks as tick}
									<span class="ruler-tick" style={`left:${tick.x}px`}>
										<i></i>{formatTimelineTime(tick.timestampMs, false)}
									</span>
								{/each}
							</div>
							<div class="event-field" style={`height:${totalTrackHeight}px`}>
								{#each scale.gaps as gap}
									<div class="idle-gap" style={`left:${xForTimestamp((gap.startMs + gap.endMs) / 2, scale)}px`}>
										<span>{gap.label}</span>
									</div>
								{/each}
								<div class="playhead" class:live={followLive} style={`left:${playheadX}px`} aria-hidden="true"><span></span></div>
								{#each tracks as track}
									<div class={`timeline-track ${track.category}`} class:active-track={inspectedEvent?.category === track.category} style={`height:${track.height}px`}>
										{#each track.events as event (event.id)}
											<button
												type="button"
												class={`event-clip ${event.category} status-${event.status}`}
												class:selected={selectedEventId === event.id}
												aria-current={selectedEventId === event.id ? 'true' : undefined}
												style={`left:${event.x}px;top:${10 + event.lane * 26}px;width:${event.width}px;font-size:${(0.6875 * clipLabelScale).toFixed(3)}rem`}
												onclick={() => selectEvent(event)}
												aria-label={`${track.label}: ${event.title}, ${event.actorLabel}, ${statusLabel(event.status)}, ${formatTimelineTime(event.timestamp)}`}
												title={`${event.title}\n${formatTimelineTime(event.timestamp)}`}
											>
												<span class="clip-state"></span>
												<span class="clip-title">{event.title}</span>
												{#if event.status === 'error'}<span class="clip-error" aria-hidden="true">!</span>{/if}
											</button>
										{/each}
									</div>
								{/each}
							</div>
							</div>
						</div>
					</div>
				</div>

				<div class="playback-bar" class:has-live={isLiveSession}>
					<button type="button" class="play-button" onclick={togglePlayback} aria-label={isPlaying ? 'Pause timeline replay' : 'Play timeline replay'}>
						{#if isPlaying}
							<svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><rect x="3" y="2" width="3" height="12"/><rect x="10" y="2" width="3" height="12"/></svg>
						{:else}
							<svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><path d="M3 2.5v11l10-5.5z"/></svg>
						{/if}
					</button>
					<label class="speed-control">
						<span class="sr-only">Playback speed</span>
						<select bind:value={playbackSpeed} aria-label="Playback speed">
							<option value={1}>1×</option>
							<option value={4}>4×</option>
							<option value={16}>16×</option>
						</select>
					</label>
					<span class="playback-time">{formatTimelineTime(playheadTime)}</span>
					<label class="scrubber">
						<span class="sr-only">Timeline playhead</span>
						<input type="range" min="0" max={scale.width} step="1" value={playheadX} oninput={scrub} aria-label="Timeline position" aria-valuetext={formatTimelineTime(playheadTime)} />
					</label>
					{#if isLiveSession}
					<button type="button" class:active={followLive} class="live-button" onclick={jumpLive} aria-pressed={followLive} aria-label="Follow live timeline">
						<span></span><span class="live-label-full">Follow live</span><span class="live-label-short">Live</span>
					</button>
					{/if}
				</div>
			</section>

			<aside class="event-inspector" class:open={inspectorOpen} role="region" aria-labelledby="timeline-inspector-heading">
				<div class="inspector-heading">
					<div class="inspector-title">
						<span class="inspector-icon">⌁</span>
						<h2 id="timeline-inspector-heading">
							{#if inspectedEvent && inspected}
								{inspectorHeading(inspectedEvent, inspected.kindLabel)}
							{:else}
								Event detail
							{/if}
						</h2>
					</div>
					<div class="inspector-actions">
						<span class="source-badge">{timeline?.source === 'conversationFallback' ? 'Partial' : 'Recorded'}</span>
						<button
							type="button"
							class="inspector-toggle"
							aria-expanded={inspectorOpen}
							aria-controls="timeline-inspector-body"
							aria-label={inspectorOpen ? 'Collapse event detail' : 'Expand event detail'}
							onclick={() => inspectorOpen = !inspectorOpen}
						><span aria-hidden="true">⌃</span></button>
					</div>
				</div>
				{#if inspectedEvent && inspected}
					<div class="inspector-tabs" role="tablist" aria-label="Event inspector sections">
						{#each inspected.tabs as tab}
							<button
								type="button"
								role="tab"
								id={`inspector-tab-${tab}`}
								aria-selected={activeInspectorTab === tab}
								aria-controls={`inspector-panel-${tab}`}
								tabindex={activeInspectorTab === tab ? 0 : -1}
								class:active={activeInspectorTab === tab}
								onclick={() => selectInspectorTab(tab)}
							>{tab}</button>
						{/each}
					</div>
				{/if}
				<div id="timeline-inspector-body" class="inspector-body">
					{#if inspectedEvent && inspected}
						<div class="inspector-content">
							{#if activeInspectorTab === 'summary'}
								<div id="inspector-panel-summary" role="tabpanel" aria-labelledby="inspector-tab-summary">
									<details class="inspect-block" open>
										<summary>Metadata</summary>
										<dl>
											<div><dt>Kind</dt><dd><span class={`event-kind ${inspectedEvent.category} ${inspected.kindLabel.toLowerCase()}`}>{inspected.kindLabel}</span></dd></div>
											<div><dt>Title</dt><dd>{inspectedEvent.title}</dd></div>
											<div><dt>Hierarchy</dt><dd>{inspected.hierarchy}</dd></div>
											<div><dt>Status</dt><dd class={`status-${inspectedEvent.status}`}><span></span>{statusLabel(inspectedEvent.status)}</dd></div>
											<div><dt>Actor</dt><dd>{inspectedEvent.actorLabel}</dd></div>
											{#if inspectedEvent.toolName}<div><dt>Tool</dt><dd>{inspectedEvent.toolName}</dd></div>{/if}
										</dl>
									</details>

									{#if inspected.contentText}
										<details class="inspect-block" open>
											<summary>Content</summary>
											<pre>{inspected.contentText}</pre>
										</details>
									{/if}

									{#if inspected.payloadText}
										<details class="inspect-block" open>
											<summary>Payload</summary>
											{@render structuredBlock(inspected.payloadTree, inspected.payloadText)}
										</details>
									{/if}

									{#if inspected.resultText}
										<details class="inspect-block" open>
											<summary>{inspectedEvent.status === 'error' ? 'Result · error' : 'Result'}</summary>
											{@render structuredBlock(inspected.resultTree, inspected.resultText)}
										</details>
									{/if}

									<details class="inspect-block">
										<summary>Timing</summary>
										{@render timingBlock(inspected)}
									</details>

									{#if inspectedEvent.conversationIndex != null}
										<button type="button" class="conversation-link" onclick={openInspectedConversation}>
											Open in conversation <span aria-hidden="true">↗</span>
										</button>
									{/if}
								</div>
							{:else if activeInspectorTab === 'payload' && inspected.payloadText}
								<div id="inspector-panel-payload" role="tabpanel" aria-labelledby="inspector-tab-payload">
									{@render structuredBlock(inspected.payloadTree, inspected.payloadText)}
									{#if inspectedEvent.files?.length}
										<section class="inspect-files">
											<h4>{inspectedEvent.inferred ? 'Recorded paths' : 'Files'}</h4>
											<ul class="file-list">
												{#each inspectedEvent.files as file}<li title={file}>{file}</li>{/each}
											</ul>
											{#if inspectedEvent.inferred}<p class="inference-note">From tool arguments; this does not prove the final filesystem state.</p>{/if}
										</section>
									{/if}
								</div>
							{:else if activeInspectorTab === 'result' && inspected.resultText}
								<div id="inspector-panel-result" role="tabpanel" aria-labelledby="inspector-tab-result">
									{@render structuredBlock(inspected.resultTree, inspected.resultText)}
								</div>
							{:else if activeInspectorTab === 'schema' && inspected.schema}
								<div id="inspector-panel-schema" role="tabpanel" aria-labelledby="inspector-tab-schema">
									<dl class="schema-meta">
										<div><dt>Tool</dt><dd>{inspected.schema.name}</dd></div>
									</dl>
									<p class="schema-copy">{inspected.schema.description}</p>
									<p class="inference-note">c9watch's short description of this tool, not a provider schema.</p>
								</div>
							{:else}
								<div id="inspector-panel-timing" role="tabpanel" aria-labelledby="inspector-tab-timing">
									{@render timingBlock(inspected)}
								</div>
							{/if}
						</div>
					{:else}
						<div class="inspector-empty"><p>Play the timeline or select an event to inspect what happened.</p></div>
					{/if}
				</div>
			</aside>
		</div>
	{/if}
</div>

<style>
	.timeline-shell {
		--timeline-control-height: 32px;
		--timeline-inspector-peek: 40px;
		position: relative;
		display: flex;
		flex-direction: column;
		min-height: 0;
		height: 100%;
		overflow: hidden;
		background: var(--bg-card);
		color: var(--text-primary);
	}

	.sr-only {
		position: absolute;
		width: 1px;
		height: 1px;
		padding: 0;
		margin: -1px;
		overflow: hidden;
		clip: rect(0, 0, 0, 0);
		white-space: nowrap;
		border: 0;
	}

	.timeline-toolbar {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-md);
		padding: var(--space-md) var(--space-lg);
		border-bottom: 1px solid var(--border-muted);
		background: var(--bg-elevated);
	}

	.quick-filters {
		display: inline-flex;
		align-items: center;
		gap: 2px;
		padding: 2px;
		border: 1px solid var(--border-muted);
		background: var(--bg-base);
	}

	.timeline-search-group {
		display: flex;
		align-items: center;
		gap: var(--space-xs);
	}

	.quick-filters button,
	.mobile-filter-toggle,
	.live-button,
	.conversation-link,
	.timeline-state button,
	.no-filter-results button {
		min-height: var(--timeline-control-height);
		padding: 0 var(--space-md);
		border: 1px solid var(--border-default);
		font-family: var(--font-mono);
		font-size: 0.7rem;
		letter-spacing: 0.04em;
		color: var(--text-secondary);
		text-transform: uppercase;
		transition: color 120ms linear, border-color 120ms linear, background 120ms linear;
	}

	.quick-filters button:hover,
	.mobile-filter-toggle:hover,
	.live-button:hover,
	.conversation-link:hover,
	.timeline-state button:hover,
	.no-filter-results button:hover {
		color: var(--text-primary);
		border-color: var(--text-secondary);
	}

	.quick-filters button {
		min-height: calc(var(--timeline-control-height) - 6px);
		border: 0;
	}

	.quick-filters button.active {
		color: var(--text-primary);
		background: var(--bg-elevated);
		box-shadow: inset 0 0 0 1px var(--border-default);
	}

	.quick-filters button.error-active {
		color: var(--accent-red);
	}

	.mobile-filter-toggle,
	.mobile-actor-filter { display: none; }
	.mobile-filter-toggle span { min-width: 16px; padding: 1px 4px; background: var(--text-primary); color: var(--bg-base); font-size: 0.625rem; text-align: center; }
	.mobile-filter-toggle.active { color: var(--text-primary); border-color: var(--text-secondary); }

	.search-field {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		width: min(26vw, 300px);
		height: var(--timeline-control-height);
		padding: 0 var(--space-md);
		border: 1px solid var(--border-default);
		background: var(--bg-base);
		color: var(--text-secondary);
	}

	.search-field:focus-within {
		border-color: var(--border-focus);
		color: var(--text-primary);
	}

	.search-field input {
		width: 100%;
		min-width: 0;
		border: 0;
		outline: 0;
		font-family: var(--font-mono);
		font-size: 0.75rem;
	}

	.search-field input::placeholder { color: var(--text-muted); opacity: 1; }

	.actor-filter select {
		height: var(--timeline-control-height);
		max-width: 150px;
		padding: 0 28px 0 var(--space-md);
		border: 1px solid var(--border-default);
		outline: 0;
		font-family: var(--font-mono);
		font-size: 0.7rem;
		background: var(--bg-elevated);
		color: var(--text-secondary);
	}

	.actor-filter select:focus-visible { border-color: var(--border-focus); }

	.coverage-notice {
		border-bottom: 1px solid color-mix(in srgb, var(--accent-amber) 35%, var(--border-muted));
		background: color-mix(in srgb, var(--accent-amber) 5%, var(--bg-card));
		font-family: var(--font-mono);
		font-size: 0.7rem;
		color: var(--text-secondary);
	}

	.coverage-notice details { width: 100%; }
	.coverage-notice summary {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		min-height: 32px;
		padding: 0 var(--space-lg);
		cursor: pointer;
		list-style: none;
	}
	.coverage-notice summary::-webkit-details-marker { display: none; }
	.coverage-notice summary span { color: var(--accent-amber); text-transform: uppercase; letter-spacing: 0.06em; }
	.coverage-notice summary small { color: var(--text-secondary); }
	.coverage-notice summary em { margin-left: auto; color: var(--text-muted); font-size: 0.625rem; font-style: normal; text-transform: uppercase; letter-spacing: 0.06em; }
	.coverage-notice details[open] summary em { color: var(--text-primary); }
	.coverage-notice p { padding: 0 var(--space-lg) var(--space-sm); max-width: 80ch; line-height: 1.5; }

	.timeline-workspace {
		display: grid;
		grid-template-columns: minmax(0, 1fr) clamp(240px, 20vw, 280px);
		min-height: 0;
		flex: 1;
	}

	.timeline-main {
		position: relative;
		display: flex;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
	}

	.timeline-chart {
		display: grid;
		grid-template-columns: clamp(140px, 16%, 176px) minmax(0, 1fr);
		min-height: 0;
		flex: 1;
		overflow-y: auto;
	}

	.track-labels {
		position: relative;
		z-index: 3;
		background: var(--bg-elevated);
		border-right: 1px solid var(--border-default);
	}

	.ruler-label,
	.time-ruler {
		height: 42px;
		border-bottom: 1px solid var(--border-default);
	}

	.ruler-label {
		display: flex;
		align-items: center;
		gap: var(--space-xs);
		padding: 0 var(--space-md);
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		color: var(--text-muted);
		white-space: nowrap;
	}

	.ruler-label span { color: var(--text-primary); }
	.ruler-label small { font-size: 0.625rem; text-transform: uppercase; letter-spacing: 0.04em; }

	.track-label {
		display: grid;
		grid-template-columns: 8px minmax(0, 1fr) auto;
		align-items: center;
		gap: var(--space-sm);
		padding: 0 var(--space-md);
		border-bottom: 1px solid var(--border-muted);
		font-family: var(--font-mono);
		transition: color var(--transition-fast), background var(--transition-fast);
	}
	.track-label.active-track { background: color-mix(in srgb, var(--text-primary) 4%, var(--bg-elevated)); }

	.track-label strong {
		min-width: 0;
		overflow: hidden;
		font-size: 0.6875rem;
		font-weight: 500;
		line-height: 1.2;
		color: var(--text-secondary);
		text-transform: uppercase;
		letter-spacing: 0.04em;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.track-label-short { display: none; }

	.track-label small { font-size: 0.65rem; color: var(--text-muted); font-variant-numeric: tabular-nums; }

	.track-dot { width: 6px; height: 6px; background: var(--text-secondary); }
	.track-dot.command { background: var(--accent-amber); }
	.track-dot.file { background: var(--accent-green); }
	.track-dot.agent { background: var(--accent-purple); }
	.track-dot.attention { background: var(--accent-red); }

	.timeline-scroll-frame {
		position: relative;
		min-width: 0;
		overflow: hidden;
	}
	.timeline-scroll-frame::before,
	.timeline-scroll-frame::after {
		content: '';
		position: absolute;
		z-index: 8;
		top: 0;
		bottom: 0;
		width: 28px;
		opacity: 0;
		pointer-events: none;
		transition: opacity var(--transition-fast);
	}
	.timeline-scroll-frame::before { left: 0; background: linear-gradient(to right, var(--bg-base), transparent); }
	.timeline-scroll-frame::after { right: 0; background: linear-gradient(to left, var(--bg-base), transparent); }
	.timeline-scroll-frame.can-scroll-left::before,
	.timeline-scroll-frame.can-scroll-right::after { opacity: 0.88; }

	.timeline-scroll {
		width: 100%;
		height: 100%;
		overflow-x: auto;
		overflow-y: hidden;
		overscroll-behavior-x: contain;
		touch-action: pan-x;
		-webkit-overflow-scrolling: touch;
		background: var(--bg-base);
	}

	.timeline-surface { position: relative; min-height: calc(42px + var(--tracks-height)); cursor: ew-resize; }

	.time-ruler {
		position: relative;
		background: var(--bg-elevated);
		background-image: linear-gradient(to right, transparent calc(100% - 1px), var(--border-muted) calc(100% - 1px));
		background-size: 20px 100%;
	}

	.ruler-tick {
		position: absolute;
		bottom: 6px;
		transform: translateX(-1px);
		font-family: var(--font-mono);
		font-size: 0.66rem;
		color: var(--text-muted);
		white-space: nowrap;
		font-variant-numeric: tabular-nums;
	}

	.ruler-tick i { display: block; width: 1px; height: 8px; margin-bottom: 3px; background: var(--text-muted); opacity: 0.7; }

	.event-field { position: relative; }

	.timeline-track {
		position: relative;
		border-bottom: 1px solid var(--border-muted);
		background: color-mix(in srgb, var(--bg-card) 92%, transparent);
		transition: background var(--transition-fast);
	}

	.timeline-track:nth-child(even) { background: var(--bg-elevated); }
	.timeline-track.active-track { background: color-mix(in srgb, var(--text-primary) 4%, var(--bg-card)); }

	.event-clip {
		position: absolute;
		display: flex;
		align-items: center;
		gap: 6px;
		height: 20px;
		min-width: 20px;
		padding: 0 7px;
		overflow: hidden;
		border: 1px solid var(--text-muted);
		background: var(--bg-card-hover);
		cursor: pointer;
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		line-height: 1;
		color: var(--text-secondary);
		text-align: left;
		transition: border-color 120ms linear, background 120ms linear, color 120ms linear;
	}

	.event-clip:hover { color: var(--text-primary); border-color: var(--text-primary); z-index: 3; }
	.event-clip.selected { outline: 1px solid var(--text-primary); outline-offset: 2px; color: var(--text-primary); z-index: 4; }
	.event-clip.command { border-color: color-mix(in srgb, var(--accent-amber) 65%, var(--border-default)); color: color-mix(in srgb, var(--accent-amber) 72%, var(--text-primary)); background: color-mix(in srgb, var(--accent-amber) 7%, var(--bg-card)); }
	.event-clip.file { border-color: color-mix(in srgb, var(--accent-green) 55%, var(--border-default)); color: color-mix(in srgb, var(--accent-green) 72%, var(--text-primary)); background: color-mix(in srgb, var(--accent-green) 6%, var(--bg-card)); }
	.event-clip.agent { border-color: color-mix(in srgb, var(--accent-purple) 70%, var(--border-default)); color: color-mix(in srgb, var(--accent-purple) 72%, var(--text-primary)); background: color-mix(in srgb, var(--accent-purple) 9%, var(--bg-card)); }
	.event-clip.attention,
	.event-clip.status-error { border-color: var(--accent-red); color: color-mix(in srgb, var(--accent-red) 72%, var(--text-primary)); background: color-mix(in srgb, var(--accent-red) 8%, var(--bg-card)); }

	.clip-state { flex: 0 0 auto; width: 5px; height: 5px; background: currentColor; opacity: 0.9; }
	.status-running .clip-state { animation: clip-pulse 1.4s linear infinite; }
	.clip-title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
	.clip-error { margin-left: auto; font-weight: 700; }

	.idle-gap {
		position: absolute;
		z-index: 1;
		top: 0;
		bottom: 0;
		width: 14px;
		transform: translateX(-7px);
		border-left: 1px dashed var(--border-default);
		border-right: 1px dashed var(--border-default);
		background: color-mix(in srgb, var(--text-muted) 3%, transparent);
		pointer-events: none;
	}

	.idle-gap span {
		position: absolute;
		top: 5px;
		left: 50%;
		transform: translateX(-50%);
		padding: 2px 5px;
		border: 1px solid var(--border-default);
		background: var(--bg-elevated);
		font-family: var(--font-mono);
		font-size: 0.62rem;
		color: var(--text-muted);
		white-space: nowrap;
		text-transform: uppercase;
	}

	.playhead {
		position: absolute;
		z-index: 5;
		top: 0;
		bottom: 0;
		width: 1px;
		background: var(--text-primary);
		pointer-events: none;
	}

	.playhead span { position: absolute; top: -1px; left: -4px; width: 9px; height: 6px; background: var(--text-primary); }
	.playhead.live,
	.playhead.live span { background: var(--accent-green); }

	.playback-bar {
		display: grid;
		grid-template-columns: 32px 64px 88px minmax(120px, 1fr);
		align-items: center;
		gap: var(--space-sm);
		min-height: 54px;
		padding: 0 var(--space-md);
		border-top: 1px solid var(--border-muted);
		background: var(--bg-elevated);
	}

	.playback-bar.has-live {
		grid-template-columns: 32px 64px 88px minmax(120px, 1fr) auto;
	}

	.play-button {
		display: grid;
		place-items: center;
		width: 32px;
		height: 32px;
		border: 1px solid var(--border-default);
		color: var(--text-primary);
	}

	.play-button:hover { border-color: var(--text-primary); }
	.speed-control select {
		width: 64px;
		height: var(--timeline-control-height);
		padding: 0 var(--space-sm);
		border: 1px solid var(--border-default);
		outline: 0;
		background: var(--bg-elevated);
		font-family: var(--font-mono);
		font-size: 0.6875rem;
		color: var(--text-secondary);
	}
	.speed-control select:hover,
	.speed-control select:focus-visible { border-color: var(--text-primary); color: var(--text-primary); }
	.playback-time { font-family: var(--font-mono); font-size: 0.72rem; color: var(--text-secondary); font-variant-numeric: tabular-nums; }
	.scrubber { display: flex; align-items: center; min-width: 0; min-height: var(--timeline-control-height); }
	.scrubber input { width: 100%; accent-color: var(--accent-green); }
	.live-button { display: flex; align-items: center; gap: var(--space-sm); }
	.live-button > span:first-child { flex: 0 0 auto; width: 6px; height: 6px; background: var(--text-muted); }
	.live-button.active { color: var(--accent-green); border-color: color-mix(in srgb, var(--accent-green) 55%, var(--border-default)); }
	.live-button.active > span:first-child { background: var(--accent-green); }
	.live-label-short { display: none; }

	.event-inspector {
		display: flex;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
		border-left: 1px solid var(--border-default);
		background: var(--bg-elevated);
	}

	.inspector-heading {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-sm);
		min-height: 36px;
		padding: 0 var(--space-lg);
		border-bottom: 1px solid var(--border-muted);
		color: var(--text-secondary);
	}

	.inspector-title,
	.inspector-actions { display: flex; align-items: center; gap: var(--space-sm); min-width: 0; }
	.inspector-title h2 { min-width: 0; font-family: var(--font-pixel); font-size: 0.75rem; font-weight: 500; letter-spacing: 0.1em; color: var(--text-muted); text-transform: uppercase; }
	.inspector-icon { color: var(--text-primary); }
	.source-badge { padding: 2px 5px; border: 1px solid var(--border-default); font-family: var(--font-mono); font-size: 0.5625rem; line-height: 1.2; letter-spacing: 0.04em; color: var(--text-muted); text-transform: uppercase; }
	.inspector-toggle { display: none; place-items: center; width: var(--timeline-inspector-peek); height: var(--timeline-inspector-peek); color: var(--text-secondary); }
	.inspector-toggle span { transition: transform var(--transition-normal); }
	.event-inspector.open .inspector-toggle span { transform: rotate(180deg); }
	.inspector-body { min-height: 0; flex: 1; overflow-y: auto; }
	.inspector-tabs {
		display: flex;
		flex-wrap: wrap;
		gap: 0;
		padding: 0 var(--space-lg);
		border-bottom: 1px solid var(--border-muted);
		background: var(--bg-elevated);
	}
	.inspector-tabs button {
		height: 32px;
		padding: 0 var(--space-md);
		margin-bottom: -1px;
		border: 0;
		border-bottom: 1px solid transparent;
		background: transparent;
		font-family: var(--font-mono);
		font-size: 0.625rem;
		letter-spacing: 0.06em;
		text-transform: uppercase;
		color: var(--text-muted);
	}
	.inspector-tabs button:hover { color: var(--text-secondary); }
	.inspector-tabs button.active {
		color: var(--text-primary);
		border-bottom-color: var(--text-primary);
	}
	.inspector-content { padding: var(--space-lg); }
	.event-kind {
		font-family: var(--font-mono);
		font-size: 0.64rem;
		color: var(--text-secondary);
		text-transform: uppercase;
		letter-spacing: 0.08em;
	}
	.event-kind.command,
	.event-kind.tool { color: var(--accent-amber); }
	.event-kind.file { color: var(--accent-green); }
	.event-kind.agent { color: var(--accent-purple); }
	.event-kind.attention,
	.event-kind.error,
	.event-kind.attn { color: var(--accent-red); }
	.event-kind.conversation,
	.event-kind.user { color: var(--accent-blue); }
	.event-kind.assistant { color: var(--accent-purple); }
	.inspector-content dl { display: flex; flex-direction: column; gap: var(--space-md); }
	.inspector-content dl div { display: grid; grid-template-columns: 76px minmax(0, 1fr); gap: var(--space-sm); }
	.inspector-content dt,
	.inspect-block summary,
	.inspect-files h4 {
		font-family: var(--font-mono);
		font-size: 0.64rem;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.06em;
	}
	.inspector-content dd { min-width: 0; margin: 0; font-family: var(--font-mono); font-size: 0.72rem; color: var(--text-secondary); overflow-wrap: anywhere; }
	.inspector-content dd[class^='status-'] { display: flex; align-items: center; gap: 6px; }
	.inspector-content dd[class^='status-'] span { width: 5px; height: 5px; background: currentColor; }
	.inspector-content dd.status-success { color: var(--accent-green); }
	.inspector-content dd.status-running { color: var(--accent-purple); }
	.inspector-content dd.status-error { color: var(--accent-red); }
	.inspector-content dd.status-attention { color: var(--accent-amber); }
	.inspect-block { margin-top: var(--space-lg); }
	.inspect-block:first-child { margin-top: 0; }
	.inspect-block summary { cursor: pointer; min-height: 32px; display: flex; align-items: center; list-style: none; }
	.inspect-block summary::-webkit-details-marker { display: none; }
	.inspect-block summary::before {
		content: '›';
		margin-right: var(--space-sm);
		color: var(--text-muted);
	}
	.inspect-block[open] > summary::before { content: '⌄'; }
	.inspect-block pre,
	.json-tree {
		max-height: 240px;
		overflow: auto;
		padding: var(--space-md);
		border: 1px solid var(--border-muted);
		background: var(--bg-base);
		font-family: var(--font-mono);
		font-size: 0.7rem;
		line-height: 1.5;
		color: var(--text-secondary);
	}
	.inspect-block pre {
		white-space: pre-wrap;
		word-break: break-word;
	}
	.json-row { display: grid; grid-template-columns: minmax(72px, max-content) minmax(0, 1fr); gap: var(--space-sm); align-items: start; }
	.json-key { color: var(--accent-blue); overflow-wrap: anywhere; }
	.json-key::after { content: ':'; color: var(--text-muted); }
	.json-string,
	.json-number,
	.json-boolean,
	.json-null,
	.json-empty { min-width: 0; overflow-wrap: anywhere; white-space: pre-wrap; }
	.json-string { color: var(--text-secondary); }
	.json-number { color: var(--text-primary); }
	.json-boolean { color: var(--accent-purple); }
	.json-null,
	.json-empty { color: var(--text-muted); }
	.inspect-files { margin-top: var(--space-lg); }
	.inspect-files h4 { margin-bottom: var(--space-sm); }
	.schema-meta { margin-bottom: var(--space-lg); }
	.schema-copy { font-family: var(--font-mono); font-size: 0.75rem; line-height: 1.55; color: var(--text-secondary); }
	.file-list { display: flex; flex-direction: column; gap: 4px; list-style: none; }
	.file-list li { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-family: var(--font-mono); font-size: 0.7rem; color: var(--text-secondary); }
	.inference-note { margin-top: var(--space-sm); font-family: var(--font-mono); font-size: 0.64rem; line-height: 1.45; color: var(--text-muted); }
	.conversation-link { width: 100%; margin-top: var(--space-xl); display: flex; align-items: center; justify-content: space-between; }
	.inspector-empty { display: grid; place-items: center; min-height: 220px; padding: var(--space-xl); font-family: var(--font-mono); font-size: 0.75rem; line-height: 1.5; color: var(--text-muted); text-align: center; }

	.no-filter-results {
		position: absolute;
		z-index: 8;
		top: var(--space-md);
		left: 50%;
		transform: translateX(-50%);
		display: flex;
		align-items: center;
		gap: var(--space-md);
		padding: var(--space-sm) var(--space-md);
		border: 1px solid var(--border-default);
		background: var(--bg-elevated);
		font-family: var(--font-mono);
		font-size: 0.7rem;
		color: var(--text-secondary);
	}
	.no-filter-results button { min-height: 28px; color: var(--text-primary); }

	.timeline-loading { flex: 1; padding: var(--space-xl); }
	.loading-copy { margin-bottom: var(--space-lg); font-family: var(--font-mono); font-size: 0.75rem; color: var(--text-secondary); }
	.skeleton-track { display: flex; align-items: center; gap: var(--space-lg); height: 58px; border-bottom: 1px solid var(--border-muted); }
	.skeleton-track span,
	.skeleton-track i { display: block; height: 12px; background: var(--border-muted); animation: skeleton-pulse 1.2s linear infinite; }
	.skeleton-track span { width: 110px; }
	.skeleton-track i:nth-child(2) { width: 16%; }
	.skeleton-track i:nth-child(3) { width: 26%; }
	.skeleton-track i:nth-child(4) { width: 12%; }

	.timeline-state { display: grid; place-items: center; align-content: center; gap: var(--space-md); flex: 1; padding: var(--space-xl); text-align: center; }
	.timeline-state .state-mark { display: grid; place-items: center; width: 36px; height: 36px; border: 1px solid var(--border-default); font-family: var(--font-mono); color: var(--text-secondary); }
	.timeline-state h3 { font-size: 1rem; }
	.timeline-state p { max-width: 52ch; font-family: var(--font-mono); font-size: 0.75rem; line-height: 1.55; color: var(--text-secondary); }

	@keyframes clip-pulse { 50% { opacity: 0.25; } }
	@keyframes skeleton-pulse { 50% { background: var(--border-default); } }

	@media (max-width: 1100px) {
		.timeline-toolbar { align-items: stretch; flex-direction: column; }
		.quick-filters { align-self: flex-start; }
		.timeline-search-group { width: 100%; }
		.search-field { flex: 1; width: auto; }
		.timeline-workspace { grid-template-columns: minmax(0, 1fr) clamp(232px, 27vw, 260px); }
	}

	@media (max-width: 760px) {
		.timeline-shell {
			--timeline-control-height: 44px;
			--timeline-inspector-peek: 44px;
		}
		.timeline-toolbar { gap: var(--space-sm); padding: var(--space-sm); }
		.timeline-search-group { order: 1; align-items: stretch; }
		.search-field { height: var(--timeline-control-height); }
		.desktop-actor-filter { display: none; }
		.mobile-filter-toggle { display: flex; align-items: center; justify-content: center; gap: var(--space-xs); flex: 0 0 auto; }
		.quick-filters {
			order: 2;
			display: none;
			grid-template-columns: repeat(3, minmax(0, 1fr));
			align-self: stretch;
			gap: 2px;
		}
		.quick-filters.mobile-open { display: grid; }
		.quick-filters button { min-width: 0; min-height: var(--timeline-control-height); padding: 0 var(--space-sm); }
		.mobile-actor-filter {
			grid-column: 1 / -1;
			display: grid;
			grid-template-columns: auto minmax(0, 1fr);
			align-items: center;
			gap: var(--space-sm);
			padding: 2px;
			font-family: var(--font-mono);
			font-size: 0.6875rem;
			letter-spacing: 0.04em;
			color: var(--text-muted);
			text-transform: uppercase;
		}
		.mobile-actor-filter select { width: 100%; max-width: none; background: var(--bg-elevated); }
		.coverage-notice summary { min-height: var(--timeline-control-height); padding: 0 var(--space-md); }
		.coverage-notice p { padding-inline: var(--space-md); }
		.timeline-workspace { position: relative; grid-template-columns: minmax(0, 1fr); overflow: hidden; }
		.timeline-main { min-height: 0; padding-bottom: var(--timeline-inspector-peek); }
		.timeline-chart { grid-template-columns: 104px minmax(0, 1fr); }
		.track-label { padding: 0 var(--space-sm); grid-template-columns: 6px minmax(0, 1fr) auto; }
		.track-label-full { display: none; }
		.track-label-short { display: inline; }
		.playback-bar { grid-template-columns: 44px 64px minmax(72px, 1fr); min-height: 64px; padding: 0 var(--space-sm); }
		.playback-bar.has-live { grid-template-columns: 44px 64px minmax(72px, 1fr) auto; }
		.play-button { width: 44px; height: 44px; }
		.speed-control select { height: 44px; }
		.playback-time { display: none; }
		.scrubber { min-height: 44px; }
		.live-button { min-height: 44px; padding: 0 var(--space-sm); }
		.no-filter-results button { min-height: 44px; }
		.event-inspector {
			position: absolute;
			z-index: 12;
			left: 0;
			right: 0;
			bottom: 0;
			max-height: min(58vh, 460px);
			border-top: 1px solid var(--border-default);
			border-left: 0;
			transform: translateY(calc(100% - var(--timeline-inspector-peek)));
			transition: transform var(--transition-normal);
		}
		.event-inspector.open { transform: translateY(0); }
		.inspector-heading { min-height: var(--timeline-inspector-peek); padding-left: var(--space-md); padding-right: 0; background: var(--bg-elevated); }
		.inspector-toggle { display: grid; flex: 0 0 auto; }
		.inspector-tabs { padding-inline: var(--space-md); overflow-x: auto; flex-wrap: nowrap; }
		.inspector-tabs button { height: 44px; }
		.inspect-block summary { min-height: 44px; }
		.inspector-body { max-height: calc(min(58vh, 460px) - var(--timeline-inspector-peek) - 44px); padding-bottom: env(safe-area-inset-bottom); }
	}

	@media (max-width: 480px) {
		.timeline-chart { grid-template-columns: 88px minmax(0, 1fr); }
		.track-label { grid-template-columns: 6px minmax(0, 1fr); }
		.track-label > small { display: none; }
		.track-label strong { font-size: 0.625rem; }
		.ruler-label { padding: 0 var(--space-sm); }
		.ruler-label small { display: none; }
		.quick-filters { grid-template-columns: repeat(2, minmax(0, 1fr)); }
		.live-label-full { display: none; }
		.live-label-short { display: inline; }
		.playback-bar { grid-template-columns: 44px 64px minmax(64px, 1fr); gap: 6px; }
		.playback-bar.has-live { grid-template-columns: 44px 64px minmax(64px, 1fr) 64px; }
		.inspector-content { padding: var(--space-md); }
	}

	@media (pointer: coarse) {
		.play-button,
		.speed-control select,
		.live-button,
		.mobile-filter-toggle,
		.inspector-toggle,
		.inspector-tabs button { min-height: 44px; }
	}

	@media (prefers-reduced-motion: reduce) {
		.event-inspector,
		.inspector-toggle span,
		.timeline-scroll-frame::before,
		.timeline-scroll-frame::after,
		.event-clip,
		.quick-filters button,
		.skeleton-track span,
		.skeleton-track i,
		.status-running .clip-state { animation: none; transition: none; }
	}
</style>
