<script lang="ts">
	// Horizontal session timeline, ported from the owner's reference branch
	// `feature/session-timeline-polish` (look and interaction kept). Its events
	// come from the activity contract (`timelineFromActivity`), handed in by
	// the overlay; the inspector lives in the overlay's side column.
	import { onDestroy, tick, untrack } from 'svelte';
	import type { Session } from '$lib/types';
	import { SessionStatus } from '$lib/types';
	import {
		TIMELINE_CATEGORIES,
		TIMELINE_TRACKS,
		buildTimelineScale,
		countLabel,
		formatTimelineTime,
		lastIndexAtOrBefore,
		layoutTimelineTracks,
		timelineBaseWidth,
		timelineContentWidth,
		timelineTickLabels,
		visibleClips,
		xForTimestamp,
		timestampAtX,
		TIMELINE_CLIP_HEIGHT,
		TIMELINE_TRACK_PADDING,
		type PositionedTimelineEvent,
		type TimelineCategory,
		type TimelineEvent,
		type TimelineStatus,
		type TimelineTrackLayout
	} from '$lib/timeline';

	interface Props {
		session: Session;
		events: TimelineEvent[];
		onInspect?: (event: TimelineEvent | null) => void;
	}

	let { session, events, onInspect }: Props = $props();

	/**
	 * Space plays and pauses only when focus is on the page itself or inside
	 * the canvas and playback area, and never on a control that Space
	 * activates or types into.
	 */
	const SPACE_KEEPS = 'button, a, summary, [role="tab"], [role="button"], input, textarea, select, [contenteditable]:not([contenteditable="false"])';
	/** Clips are drawn only near the viewport: this far beyond each side… */
	const CLIP_MARGIN_PX = 800;
	/** …with the window moved in steps this wide, not on every scrolled pixel. */
	const CLIP_WINDOW_STEP_PX = 400;
	/** `--timeline-ruler-height`. */
	const RULER_HEIGHT_PX = 32;

	let selectedCategories = $state<TimelineCategory[]>([...TIMELINE_CATEGORIES]);
	let errorsOnly = $state(false);
	let searchQuery = $state('');
	let actorFilter = $state('all');
	let selectedEventId = $state<string | null>(null);
	let playheadEffectiveMs = $state(0);
	let followLive = $state(untrack(() => session.status === SessionStatus.Working));
	let followSessionId = $state(untrack(() => session.id));
	let isPlaying = $state(false);
	let playbackSpeed = $state(4);
	let zoomLevel = $state(1);
	let timelineScroll = $state<HTMLDivElement>();
	let timelineSurface = $state<HTMLDivElement>();
	let timelineRegion = $state<HTMLElement>();
	let timelineChart = $state<HTMLDivElement>();
	let viewLeft = $state(0);
	let viewWidth = $state(1600);
	let viewTop = $state(0);
	let viewHeight = $state(1200);
	let focusedClipId = $state<string | null>(null);
	let canScrollLeft = $state(false);
	let canScrollRight = $state(false);
	let animationFrame: number | null = null;
	let lastFrameAt = 0;
	let seeking = false;
	let zoomAnchor: { time: number; offset: number } | null = null;
	let playheadReady = false;

	let actors = $derived.by(() => {
		const map = new Map<string, string>();
		for (const event of events) map.set(event.actorId, event.actorLabel);
		return Array.from(map, ([id, label]) => ({ id, label }));
	});

	let filteredEvents = $derived.by(() => {
		const query = searchQuery.trim().toLowerCase();
		return events.filter((event) => {
			if (!selectedCategories.includes(event.category)) return false;
			if (errorsOnly && event.status !== 'error') return false;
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

	let scale = $derived(buildTimelineScale(events, timelineBaseWidth(events.length) * zoomLevel));
	// Depends on events, filters and zoom only: moving the playhead does not lay out again.
	let tracks = $derived(layoutTimelineTracks(filteredEvents, scale, selectedCategories, zoomLevel));
	let contentWidth = $derived(timelineContentWidth(tracks, scale));
	let tickLabels = $derived(timelineTickLabels(scale));
	let clipWindow = $derived.by(() => {
		const step = CLIP_WINDOW_STEP_PX;
		return {
			left: Math.floor(viewLeft / step) * step - CLIP_MARGIN_PX,
			right: Math.ceil((viewLeft + viewWidth) / step) * step + CLIP_MARGIN_PX,
			// Vertical, in the event field's coordinates (below the ruler).
			top: Math.floor(viewTop / step) * step - CLIP_MARGIN_PX - RULER_HEIGHT_PX,
			bottom: Math.ceil((viewTop + viewHeight) / step) * step + CLIP_MARGIN_PX - RULER_HEIGHT_PX
		};
	});
	// The clips drawn: those near the viewport (both ways), plus the selected
	// and the focused clip, so neither loses its element when scrolled away.
	let shownClips = $derived.by(() => {
		let trackTop = 0;
		return tracks.map((track) => {
			const firstLane = Math.floor((clipWindow.top - trackTop - TIMELINE_TRACK_PADDING) / TIMELINE_CLIP_HEIGHT);
			const lastLane = Math.ceil((clipWindow.bottom - trackTop - TIMELINE_TRACK_PADDING) / TIMELINE_CLIP_HEIGHT);
			trackTop += track.height;
			const shown = visibleClips(track, clipWindow.left, clipWindow.right).filter(
				(clip) => clip.lane >= firstLane && clip.lane <= lastLane
			);
			for (const id of [selectedEventId, focusedClipId]) {
				if (id === null || shown.some((clip) => clip.id === id)) continue;
				const kept = track.events.find((clip) => clip.id === id);
				if (kept) shown.push(kept);
			}
			return shown.sort((left, right) => left.x - right.x);
		});
	});
	// Positions of all events (sorted by time, so never falling) for the playhead lookup.
	let eventPositions = $derived(Float64Array.from(events, (event) => xForTimestamp(event.timestamp, scale)));
	let eventIndexById = $derived(new Map(events.map((event, index) => [event.id, index])));
	let totalTrackHeight = $derived(tracks.reduce((total, track) => total + track.height, 0));
	let isOverview = $derived(selectedCategories.length === TIMELINE_CATEGORIES.length);
	let showActorFilter = $derived(actors.length > 2);
	let isLiveSession = $derived(session.status === SessionStatus.Working);
	let clipLabelScale = $derived(0.82 + zoomLevel * 0.22);
	let playheadX = $derived(
		scale.effectiveDurationMs > 0
			? (playheadEffectiveMs / scale.effectiveDurationMs) * scale.width
			: 0
	);
	let playheadTime = $derived(timestampAtX(playheadX, scale));
	let inspectedEvent = $derived.by(() => {
		const selected = selectedEventId === null ? undefined : eventIndexById.get(selectedEventId);
		if (selected !== undefined) return events[selected];
		return events[lastIndexAtOrBefore(eventPositions, playheadX + 1)] ?? events[0] ?? null;
	});

	$effect(() => {
		onInspect?.(inspectedEvent);
	});

	$effect(() => {
		if (session.id !== followSessionId) {
			followSessionId = session.id;
			followLive = session.status === SessionStatus.Working;
			zoomLevel = 1;
			selectedEventId = null;
			playheadReady = false;
		} else if (session.status !== SessionStatus.Working) {
			followLive = false;
		}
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
			playheadEffectiveMs = scale.effectiveDurationMs;
			playheadReady = true;
			if (scroller) scheduleTimelineReveal(end, 0.8);
		} else if (
			(followLive && playheadEffectiveMs !== scale.effectiveDurationMs) ||
			playheadEffectiveMs > scale.effectiveDurationMs
		) {
			playheadEffectiveMs = scale.effectiveDurationMs;
		}
		if (followLive && scroller) scheduleTimelineReveal(end, 0.8);
	});

	$effect(() => {
		const scroller = timelineScroll;
		const width = contentWidth;
		const visibleTracks = tracks.length;
		void width;
		void visibleTracks;
		if (scroller) tick().then(updateScrollCues);
	});

	$effect(() => {
		const scroller = timelineScroll;
		if (!scroller || typeof ResizeObserver === 'undefined') return;
		const observer = new ResizeObserver(() => updateViewport());
		observer.observe(scroller);
		if (timelineChart) observer.observe(timelineChart);
		return () => observer.disconnect();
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
		if (selectedCategories.length === TIMELINE_CATEGORIES.length) {
			selectedCategories = [category];
			return;
		}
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

	function updateViewport() {
		if (timelineScroll) {
			viewLeft = timelineScroll.scrollLeft;
			viewWidth = timelineScroll.clientWidth;
		}
		if (timelineChart) {
			viewTop = timelineChart.scrollTop;
			viewHeight = timelineChart.clientHeight;
		}
	}

	function onTimelineScroll() {
		updateScrollCues();
		updateViewport();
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

	function setPlayheadFromX(x: number) {
		if (scale.width <= 0) {
			playheadEffectiveMs = 0;
			return;
		}
		const clamped = Math.max(0, Math.min(scale.width, x));
		playheadEffectiveMs = (clamped / scale.width) * scale.effectiveDurationMs;
	}

	function selectEvent(event: TimelineEvent) {
		selectedEventId = event.id;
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
		playheadEffectiveMs = Math.min(
			scale.effectiveDurationMs,
			playheadEffectiveMs + elapsed * playbackSpeed
		);
		if (playheadEffectiveMs >= scale.effectiveDurationMs) {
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
		if (playheadEffectiveMs >= scale.effectiveDurationMs - 1) playheadEffectiveMs = 0;
		followLive = false;
		isPlaying = true;
		lastFrameAt = 0;
		animationFrame = requestAnimationFrame(playbackFrame);
	}

	function jumpLive() {
		if (session.status !== SessionStatus.Working) return;
		stopPlayback();
		playheadEffectiveMs = scale.effectiveDurationMs;
		followLive = true;
		selectedEventId = null;
		scheduleTimelineReveal(scale.width, 0.8);
	}

	function scrub(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		setPlayheadFromX(Number(input.value));
		followLive = session.status === SessionStatus.Working && playheadEffectiveMs >= scale.effectiveDurationMs - 1;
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
		setPlayheadFromX(canvasXFromPointer(event));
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
		const next = Math.min(8, Math.max(0.5, zoomLevel * Math.exp(-event.deltaY * 0.00115)));
		if (Math.abs(next - zoomLevel) < 0.0008) return;
		zoomAnchor = { time, offset };
		zoomLevel = next;
	}

	function handleTimelineKeydown(event: KeyboardEvent) {
		if (event.key !== ' ' && event.code !== 'Space') return;
		if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
		const target = event.target instanceof Element ? event.target : null;
		const onPage = target === null || target === document.body || target === document.documentElement;
		if (!onPage) {
			if (!timelineRegion || !target || !timelineRegion.contains(target)) return;
			if (target.closest(SPACE_KEEPS) || (target instanceof HTMLElement && target.isContentEditable)) return;
		}
		event.preventDefault();
		togglePlayback();
	}

	/** Left and right arrows on a clip move to the previous or next clip of its track. */
	function onClipKeydown(event: KeyboardEvent, track: TimelineTrackLayout, clip: PositionedTimelineEvent) {
		if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
		const index = track.events.findIndex((item) => item.id === clip.id);
		const next = track.events[index + (event.key === 'ArrowRight' ? 1 : -1)];
		event.preventDefault();
		if (!next) return;
		selectedEventId = next.id;
		void tick().then(() => {
			timelineSurface?.querySelector<HTMLElement>(`[data-clip-id="${CSS.escape(next.id)}"]`)?.focus();
		});
	}

	function statusLabel(status: TimelineStatus): string {
		return status === 'neutral' ? 'Recorded' : status.charAt(0).toUpperCase() + status.slice(1);
	}

	onDestroy(() => {
		stopPlayback();
	});
</script>

<svelte:window onkeydown={handleTimelineKeydown} />

<div class="timeline-shell">
	<div class="timeline-toolbar">
		<div
			id="timeline-category-filters"
			class="quick-filters"
			role="group"
			aria-label="Timeline event filters"
		>
			<button type="button" class:active={isOverview} aria-pressed={isOverview} onclick={resetOverview}>All</button>
			{#each TIMELINE_TRACKS as track}
				<button
					type="button"
					class:active={selectedCategories.includes(track.category)}
					aria-pressed={selectedCategories.includes(track.category)}
					onclick={() => toggleCategory(track.category)}
				>{track.shortLabel}</button>
			{/each}
			<button type="button" class:error-active={errorsOnly} aria-pressed={errorsOnly} onclick={showErrorsOnly}>Errors</button>
		</div>
		<div class="timeline-search-group">
			<label class="search-field">
				<span class="sr-only">Search timeline events</span>
				<input bind:value={searchQuery} type="search" placeholder="SEARCH EVENTS…" />
			</label>
			{#if showActorFilter}
			<label class="actor-filter">
				<span class="sr-only">Filter by actor</span>
				<select bind:value={actorFilter} aria-label="Filter timeline by actor">
					<option value="all">All actors</option>
					{#each actors as actor}
						<option value={actor.id}>{actor.label}</option>
					{/each}
				</select>
			</label>
			{/if}
		</div>
	</div>

	<div class="timeline-workspace">
		<section class="timeline-main" aria-label="Session activity timeline" bind:this={timelineRegion}>
			<div class="sr-only" role="status" aria-live="polite">
				{filteredEvents.length} of {countLabel(events.length, 'timeline event', 'timeline events')} visible.
			</div>
			{#if filteredEvents.length === 0}
				<div class="no-filter-results" role="status">
					<span>No events match the current filters.</span>
					<button type="button" onclick={clearFilters}>Clear filters</button>
				</div>
			{/if}
			<div class="timeline-chart" style={`--tracks-height: ${totalTrackHeight}px`} bind:this={timelineChart} onscroll={updateViewport}>
				<div class="track-labels" aria-hidden="true">
					<div class="ruler-label"><span>{filteredEvents.length}/{events.length}</span><small>{events.length === 1 ? 'event' : 'events'}</small></div>
					{#each tracks as track}
						<div class="track-label" class:active-track={inspectedEvent?.category === track.category} style={`height:${track.height}px`}>
							<span class={`track-dot ${track.category}`}></span>
							<strong><span class="track-label-full">{track.label}</span><span class="track-label-short">{track.shortLabel}</span></strong>
							<small>{track.events.length}</small>
						</div>
					{/each}
				</div>
				<div class="timeline-scroll-frame" class:can-scroll-left={canScrollLeft} class:can-scroll-right={canScrollRight}>
					<!-- Focusable so the keyboard can scroll it (and use Space) without a clip. -->
					<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
					<div
						class="timeline-scroll"
						bind:this={timelineScroll}
						onscroll={onTimelineScroll}
						role="region"
						tabindex="0"
						aria-label="Timeline canvas. Scroll horizontally to view all events."
					>
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							class="timeline-surface"
							style={`width:${contentWidth}px`}
							bind:this={timelineSurface}
							onpointerdown={onCanvasPointerDown}
							onpointermove={onCanvasPointerMove}
							onpointerup={onCanvasPointerUp}
							onpointercancel={onCanvasPointerUp}
						>
						<div class="time-ruler">
							{#each scale.ticks as tick, index}
								<span class="ruler-tick" style={`left:${tick.x}px`}>
									<i></i>{tickLabels[index]}
								</span>
							{/each}
						</div>
						<div class="event-field" style={`height:${totalTrackHeight}px`}>
							{#each scale.gaps as gap}
								<div class="idle-gap" style={`left:${xForTimestamp((gap.startMs + gap.endMs) / 2, scale)}px`}>
									<span>{gap.label}</span>
								</div>
							{/each}
							<div class="playhead" class:live={followLive} style={`transform:translate3d(${playheadX}px,0,0)`} aria-hidden="true"><span></span></div>
							{#each tracks as track, trackIndex}
								<div class={`timeline-track ${track.category}`} class:active-track={inspectedEvent?.category === track.category} style={`height:${track.height}px`}>
									{#each shownClips[trackIndex] ?? [] as event (event.id)}
										<button
											type="button"
											data-clip-id={event.id}
											class={`event-clip ${event.category} status-${event.status}`}
											class:selected={selectedEventId === event.id}
											aria-current={selectedEventId === event.id ? 'true' : undefined}
											style={`left:${event.x}px;top:${TIMELINE_TRACK_PADDING + event.lane * TIMELINE_CLIP_HEIGHT}px;width:${event.width}px;height:${TIMELINE_CLIP_HEIGHT - 8}px;font-size:${(0.625 * clipLabelScale).toFixed(3)}rem`}
											onclick={() => selectEvent(event)}
											onkeydown={(keyEvent) => onClipKeydown(keyEvent, track, event)}
											onfocus={() => (focusedClipId = event.id)}
											onblur={() => { if (focusedClipId === event.id) focusedClipId = null; }}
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
					{isPlaying ? '⏸' : '▶'}
				</button>
				<div class="speed-group" role="group" aria-label="Playback speed">
					{#each [1, 4, 16] as speed}
						<button type="button" class:active={playbackSpeed === speed} onclick={() => playbackSpeed = speed}>{speed}×</button>
					{/each}
				</div>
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
	</div>
</div>

<style>
	.timeline-shell {
		--timeline-inset: var(--space-xl);
		--timeline-gutter-width: 220px;
		--timeline-control-height: 26px;
		--timeline-ruler-height: 32px;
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
		align-items: stretch;
		justify-content: space-between;
		gap: var(--space-md);
		padding: var(--space-sm) var(--timeline-inset);
		border-bottom: 1px solid var(--border-default);
		background: var(--bg-card);
	}

	.quick-filters,
	.speed-group {
		display: inline-flex;
		align-items: stretch;
		border: 1px solid var(--border-default);
	}

	.timeline-search-group {
		display: flex;
		align-items: stretch;
		gap: var(--space-sm);
	}

	.quick-filters button,
	.speed-group button {
		display: flex;
		align-items: center;
		min-height: var(--timeline-control-height);
		padding: 0 var(--space-sm);
		border: 0;
		background: transparent;
		font-family: var(--font-pixel);
		font-size: 10px;
		letter-spacing: 0.05em;
		color: var(--text-muted);
		text-transform: uppercase;
	}

	.quick-filters button:hover,
	.speed-group button:hover {
		color: var(--text-primary);
		background: rgba(255, 255, 255, 0.1);
	}

	.quick-filters button.active,
	.speed-group button.active {
		color: var(--text-primary);
		background: rgba(255, 255, 255, 0.1);
	}

	.quick-filters button.error-active {
		color: var(--accent-red);
		background: color-mix(in srgb, var(--accent-red) 12%, transparent);
	}

	.live-button,
	.no-filter-results button {
		padding: 2px 8px;
		border: 1px solid var(--border-default);
		background: transparent;
		font-family: var(--font-mono);
		font-size: 10px;
		letter-spacing: 0.08em;
		color: var(--text-muted);
		text-transform: uppercase;
		transition: color var(--transition-fast), border-color var(--transition-fast), background var(--transition-fast);
	}

	.live-button:hover,
	.no-filter-results button:hover {
		color: var(--text-primary);
		border-color: var(--text-muted);
	}

	.search-field {
		display: flex;
		align-items: stretch;
		width: min(28vw, 280px);
		background: var(--bg-elevated);
		border: 1px solid var(--border-default);
		color: var(--text-primary);
	}

	.search-field:focus-within {
		border-color: var(--border-focus);
	}

	.search-field input {
		width: 100%;
		min-width: 0;
		border: 0;
		outline: 0;
		padding: 0 var(--space-md);
		font-family: var(--font-mono);
		font-size: 13px;
		line-height: var(--timeline-control-height);
		background: transparent;
		color: var(--text-primary);
	}

	.search-field input::placeholder {
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
		opacity: 1;
	}

	.actor-filter {
		position: relative;
		display: flex;
		align-items: stretch;
	}

	.actor-filter::after {
		content: '▾';
		position: absolute;
		right: 8px;
		top: 50%;
		transform: translateY(-50%);
		font-size: 10px;
		color: var(--text-muted);
		pointer-events: none;
	}

	.actor-filter select {
		appearance: none;
		height: 100%;
		max-width: 160px;
		padding: 0 28px 0 var(--space-md);
		border: 1px solid var(--border-default);
		outline: 0;
		font-family: var(--font-mono);
		font-size: 13px;
		background: var(--bg-elevated);
		color: var(--text-primary);
	}

	.actor-filter select:focus-visible { border-color: var(--border-focus); }

	.timeline-workspace {
		display: grid;
		grid-template-columns: minmax(0, 1fr);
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
		grid-template-columns: var(--timeline-gutter-width) minmax(0, 1fr);
		min-height: 0;
		flex: 1;
		overflow-y: auto;
	}

	.track-labels {
		position: relative;
		z-index: 3;
		background: var(--bg-card);
		border-right: 1px solid var(--border-default);
	}

	.ruler-label,
	.time-ruler {
		height: var(--timeline-ruler-height);
		border-bottom: 1px solid var(--border-default);
	}

	.ruler-label {
		display: flex;
		align-items: center;
		gap: var(--space-xs);
		padding: 0 var(--space-lg);
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		white-space: nowrap;
		font-variant-numeric: tabular-nums;
	}

	.ruler-label span { color: var(--text-muted); opacity: 0.85; }
	.ruler-label small {
		font-family: var(--font-pixel);
		font-size: 10px;
		letter-spacing: 0.1em;
		text-transform: uppercase;
		opacity: 0.5;
	}

	.track-label {
		display: grid;
		grid-template-columns: 2px minmax(0, 1fr) auto;
		align-items: center;
		gap: var(--space-sm);
		padding: 0 var(--space-lg);
		border-bottom: 1px solid var(--border-muted);
		transition: background var(--transition-fast);
	}
	.track-label.active-track { background: rgba(255, 255, 255, 0.03); }

	.track-label strong {
		min-width: 0;
		overflow: hidden;
		font-family: var(--font-mono);
		font-size: 13px;
		font-weight: 500;
		line-height: 1.25;
		letter-spacing: 0;
		color: var(--text-secondary);
		text-transform: none;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.track-label-short { display: none; }

	.track-label small {
		flex: 0 0 auto;
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		opacity: 0.7;
		font-variant-numeric: tabular-nums;
	}

	.track-dot { width: 2px; height: 10px; background: var(--text-muted); }
	.track-dot.conversation { background: var(--text-primary); }
	.track-dot.command { background: var(--status-input); }
	.track-dot.file { background: var(--accent-blue); }
	.track-dot.tool { background: var(--accent-purple); }
	.track-dot.agent { background: var(--status-working); }

	.timeline-scroll-frame {
		position: relative;
		min-width: 0;
		overflow: hidden;
	}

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

	.timeline-surface {
		position: relative;
		min-height: calc(var(--timeline-ruler-height) + var(--tracks-height));
		cursor: ew-resize;
		user-select: none;
		touch-action: none;
	}

	.time-ruler {
		position: relative;
		background: var(--bg-card);
	}

	.ruler-tick {
		position: absolute;
		bottom: 4px;
		transform: translateX(-1px);
		font-family: var(--font-mono);
		font-size: 10px;
		color: var(--text-muted);
		white-space: nowrap;
		font-variant-numeric: tabular-nums;
	}

	.ruler-tick i { display: block; width: 1px; height: 6px; margin-bottom: 2px; background: var(--border-default); }

	.event-field { position: relative; }

	.timeline-track {
		position: relative;
		overflow: hidden;
		border-bottom: 1px solid var(--border-muted);
		background: var(--bg-base);
	}

	.timeline-track.active-track { background: rgba(255, 255, 255, 0.03); }

	.event-clip {
		position: absolute;
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 22px;
		padding: 0 8px 0 10px;
		overflow: hidden;
		border: 1px solid transparent;
		background: var(--bg-card);
		cursor: pointer;
		font-family: var(--font-mono);
		font-size: 10px;
		line-height: 1;
		letter-spacing: 0.02em;
		color: var(--text-secondary);
		text-align: left;
		transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast), box-shadow var(--transition-fast);
	}

	.event-clip:hover {
		color: var(--text-primary);
		background: rgba(255, 255, 255, 0.03);
		border-color: var(--border-muted);
		z-index: 3;
	}
	.event-clip.selected {
		color: var(--text-primary);
		box-shadow: var(--shadow-card-hover);
		z-index: 4;
	}
	.event-clip.status-error {
		color: var(--accent-red);
		background: color-mix(in srgb, var(--accent-red) 12%, transparent);
		border-color: color-mix(in srgb, var(--accent-red) 40%, transparent);
	}

	.clip-state {
		position: absolute;
		left: 0;
		top: 0;
		bottom: 0;
		width: 2px;
		height: auto;
		background: var(--text-muted);
	}
	.event-clip.conversation .clip-state { background: var(--text-primary); }
	.event-clip.command .clip-state { background: var(--status-input); }
	.event-clip.file .clip-state { background: var(--accent-blue); }
	.event-clip.tool .clip-state { background: var(--accent-purple); }
	.event-clip.agent .clip-state { background: var(--status-working); }
	.event-clip.status-error .clip-state { background: var(--accent-red); }
	.event-clip.status-interrupted .clip-state { background: var(--text-muted); }
	.status-running .clip-state { animation: clip-pulse 1.4s linear infinite; }
	.clip-title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
	.clip-error { margin-left: auto; font-weight: 700; }

	.idle-gap {
		position: absolute;
		z-index: 1;
		top: 0;
		bottom: 0;
		width: 1px;
		background: var(--border-muted);
		pointer-events: none;
	}

	.idle-gap span {
		position: absolute;
		top: 6px;
		left: 50%;
		transform: translateX(-50%);
		padding: 0 4px;
		background: var(--bg-base);
		font-family: var(--font-pixel);
		font-size: 10px;
		letter-spacing: 0.1em;
		color: var(--text-muted);
		white-space: nowrap;
		text-transform: uppercase;
	}

	.playhead {
		position: absolute;
		z-index: 5;
		top: 0;
		left: 0;
		bottom: 0;
		width: 1px;
		background: var(--text-primary);
		pointer-events: none;
		will-change: transform;
	}

	.playhead span {
		position: absolute;
		top: 0;
		left: -2px;
		width: 5px;
		height: 5px;
		background: var(--text-primary);
	}
	.playhead.live,
	.playhead.live span { background: var(--status-working); }
	.playhead.live { box-shadow: 0 0 4px var(--status-working-glow); }

	.playback-bar {
		display: flex;
		align-items: stretch;
		gap: var(--space-md);
		padding: var(--space-sm) var(--timeline-inset);
		border-top: 1px solid var(--border-default);
		background: var(--bg-card);
	}

	.play-button {
		display: grid;
		place-items: center;
		width: var(--timeline-control-height);
		min-height: var(--timeline-control-height);
		flex: 0 0 auto;
		border: 1px solid var(--border-default);
		color: var(--text-muted);
		font-size: 11px;
		line-height: 1;
		transition: color var(--transition-fast), border-color var(--transition-fast);
	}

	.play-button:hover {
		color: var(--text-primary);
		border-color: var(--text-muted);
	}
	.playback-time {
		display: flex;
		align-items: center;
		flex: 0 0 auto;
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		font-variant-numeric: tabular-nums;
	}
	.scrubber { display: flex; align-items: center; flex: 1; min-width: 0; }
	.scrubber input {
		width: 100%;
		height: 8px;
		margin: 0;
		background: transparent;
		accent-color: var(--text-primary);
		-webkit-appearance: none;
		appearance: none;
	}
	.scrubber input::-webkit-slider-runnable-track {
		height: 1px;
		background: var(--border-default);
	}
	.scrubber input::-webkit-slider-thumb {
		-webkit-appearance: none;
		width: 8px;
		height: 8px;
		margin-top: -3.5px;
		background: var(--text-primary);
		border: 0;
		cursor: pointer;
	}
	.scrubber input::-moz-range-track {
		height: 1px;
		background: var(--border-default);
		border: 0;
	}
	.scrubber input::-moz-range-thumb {
		width: 8px;
		height: 8px;
		background: var(--text-primary);
		border: 0;
		border-radius: 0;
		cursor: pointer;
	}
	.live-button { display: flex; align-items: center; gap: var(--space-sm); min-height: var(--timeline-control-height); padding: 0 8px; }
	.live-button > span:first-child { flex: 0 0 auto; width: 6px; height: 6px; background: var(--text-muted); }
	.live-button.active { color: var(--status-working); border-color: var(--status-working); }
	.live-button.active > span:first-child {
		background: var(--status-working);
		box-shadow: 0 0 4px var(--status-working-glow);
	}
	.live-label-short { display: none; }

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
		background: var(--bg-card);
		font-family: var(--font-mono);
		font-size: 13px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}
	.no-filter-results button { color: var(--text-primary); }

	@keyframes clip-pulse { 50% { opacity: 0.25; } }

	@media (max-width: 1100px) {
		.timeline-toolbar { align-items: stretch; flex-direction: column; }
		.quick-filters { align-self: flex-start; }
		.timeline-search-group { width: 100%; }
		.search-field { flex: 1; width: auto; }
	}

	@media (pointer: coarse) {
		.play-button,
		.speed-group button,
		.live-button { min-height: 44px; }
	}

	@media (prefers-reduced-motion: reduce) {
		.event-clip,
		.quick-filters button,
		.status-running .clip-state { animation: none; transition: none; }
	}
</style>
