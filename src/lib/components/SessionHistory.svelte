<script module lang="ts">
	import type { HistoryPeriod } from '$lib/history-period';

	// The tab is torn down when another one is shown. What was being looked
	// for, and how far down the list, is kept until the app closes.
	const kept = { query: '', period: 'any' as HistoryPeriod, rows: 0, scrollTop: 0 };
</script>

<script lang="ts">
	import Icon from '$lib/components/ui/Icon.svelte';
	import { onMount, tick } from 'svelte';
	import { HISTORY_PERIODS, periodStart } from '$lib/history-period';
	import { markParts, matchesQuery } from '$lib/text-search';
	import NoMatches from './NoMatches.svelte';
	import { isComposing } from '$lib/ime';
	import { projectKey, projectLabel } from '$lib/project-group';
	import { arrangeByTree, type TreeRowMeta } from '$lib/history-tree';
	import { browser } from '$app/environment';
	import { deepSearchSessions } from '$lib/api';
	import { acceptsConversation, loadPreviewConversation } from '$lib/stores/conversation-loader';
	import type { HistoryEntry, Conversation } from '$lib/types';
	import HistoryCardOverlay from './HistoryCardOverlay.svelte';
	import HistoryGoneOverlay from './HistoryGoneOverlay.svelte';
	import { isSourceGone, PROMPT_NOT_KEPT, SOURCE_GONE_BADGE } from '$lib/local-index-utils';
	import { flyIn } from '$lib/transitions';
	import { historyEntries, historyLoading, historyError, refreshSessionHistory } from '$lib/stores/history';
	import { providerFilter } from '$lib/stores/provider-filter';
	import { matchesProvider, providerFilterLabel, providerSessionKey } from '$lib/provider';
	import ProviderBadge from './ProviderBadge.svelte';
	import TreeRails from './TreeRails.svelte';
	import ReviewMark from './ReviewMark.svelte';

	// ── Props ────────────────────────────────────────────────────────
	let { activeSessionIds = new Set<string>() }: { activeSessionIds?: Set<string> } = $props();

	// ── State ────────────────────────────────────────────────────────
	let allEntries = $derived($historyEntries);
	let loading = $derived($historyLoading);
	let error = $derived($historyError);

	let query = $state(kept.query);
	let period = $state<HistoryPeriod>(kept.period);
	let sortOrder = $state<'newest' | 'oldest'>('newest');
	let groupByProject = $state(false);
	// BY TREE: grouped by project, related sessions drawn as trees.
	let byTree = $state(false);
	let collapsedProjects = $state<Set<string>>(new Set());
	let caseSensitive = $state(false);
	let wholeWord = $state(false);

	let deepSearching = $state(false);
	/** Why the conversations could not be searched. */
	let deepSearchError = $state<string | null>(null);
	// Map of sessionId → matching snippet. null = no search run yet.
	let deepSearchResults = $state<Map<string, string> | null>(null);
	const entryKey = (entry: HistoryEntry) => providerSessionKey(entry.provider, entry.sessionId);

	// Rows are drawn in pages: the first PAGE_ROWS, then PAGE_ROWS more each
	// time the sentinel below the list scrolls into view.
	const PAGE_ROWS = 100;
	let visibleRows = $state(kept.rows || PAGE_ROWS);
	let listArea = $state<HTMLDivElement>();

	// Back to where the list was when the tab was left. With a search, the rows
	// found inside conversations come later, some above the ones already there:
	// it is done again once they are in, unless the reader took over.
	let restoreTop = kept.scrollTop;
	function restoreScroll(last: boolean) {
		if (!listArea || restoreTop <= 0) return;
		listArea.scrollTop = restoreTop;
		if (last) restoreTop = 0;
	}
	function handleListScroll() {
		// Until then the list also scrolls by itself, as rows come in above.
		if (listArea && restoreTop <= 0) kept.scrollTop = listArea.scrollTop;
	}
	function takeOver() {
		restoreTop = 0;
	}

	// Conversation viewer state
	let selectedEntry = $state<HistoryEntry | null>(null);
	let conversation = $state<Conversation | null>(null);
	let conversationError = $state<string | null>(null);
	let conversationRequestId = 0;
	// ── Persistence ──────────────────────────────────────────────────
	onMount(() => {
		if (browser) {
			const savedSort = localStorage.getItem('historySort');
			if (savedSort === 'newest' || savedSort === 'oldest') sortOrder = savedSort;
			const savedGroup = localStorage.getItem('historyGroup');
			if (savedGroup === 'true') groupByProject = true;
			if (savedGroup === 'tree') {
				groupByProject = true;
				byTree = true;
			}
			if (localStorage.getItem('c9watch.historySearch.caseSensitive') === 'true')
				caseSensitive = true;
			if (localStorage.getItem('c9watch.historySearch.wholeWord') === 'true') wholeWord = true;
		}
		// History data is preloaded at app startup (see +page.svelte onMount);
		// this refresh picks up anything new if the tab was reopened later.
		refreshSessionHistory();
		if (restoreTop > 0) void tick().then(() => restoreScroll(!query.trim()));
	});

	$effect(() => {
		kept.query = query;
		kept.period = period;
		kept.rows = visibleRows;
	});

	$effect(() => {
		if (browser) localStorage.setItem('historySort', sortOrder);
	});

	$effect(() => {
		if (browser) localStorage.setItem('historyGroup', byTree ? 'tree' : String(groupByProject));
	});

	$effect(() => {
		if (browser)
			localStorage.setItem('c9watch.historySearch.caseSensitive', String(caseSensitive));
	});

	$effect(() => {
		if (browser) localStorage.setItem('c9watch.historySearch.wholeWord', String(wholeWord));
	});

	// Debounced deep search: fires 300ms after the query settles.
	// deepSearching is set only after the timer fires — no spinner during the
	// debounce window itself, which avoids flicker on every keystroke.
	$effect(() => {
		const q = query;
		const cs = caseSensitive;
		const ww = wholeWord;
		deepSearchError = null;
		if (!q.trim()) {
			deepSearchResults = null;
			deepSearching = false;
			return;
		}
		deepSearchResults = null; // clear stale results from the previous query immediately
		let cancelled = false;
		const timer = setTimeout(async () => {
			deepSearching = true;
			try {
				const hits = await deepSearchSessions(q, cs, ww);
				if (!cancelled) {
					deepSearchResults = new Map(
						hits.map((h) => [providerSessionKey(h.provider, h.sessionId), h.snippet]),
					);
				}
			} catch (e) {
				if (!cancelled) {
					console.error('Deep search failed:', e);
					deepSearchError = e instanceof Error ? e.message : String(e);
				}
			} finally {
				if (!cancelled) {
					deepSearching = false;
					void tick().then(() => restoreScroll(true));
				}
			}
		}, 300);
		return () => {
			cancelled = true;
			clearTimeout(timer);
		};
	});

	function entryTitle(entry: HistoryEntry): string {
		return entry.customTitle || entry.codexTitle || entry.cursorTitle || entry.aiTitle || '';
	}

	/** The project a row names: its repository, and the worktree it ran in. */
	function rowProject(entry: HistoryEntry): string {
		const name = entry.repoRoot ? projectLabel(entry.repoRoot) : entry.projectName;
		return entry.worktree ? `${name} · ${entry.worktree}` : name;
	}

	// ── Filtering & sorting ──────────────────────────────────────────
	let filtered = $derived.by(() => {
		let entries = allEntries.filter((entry) => matchesProvider(entry, $providerFilter));

		if (query.trim()) {
			const options = { caseSensitive, wholeWord };
			entries = entries.filter((e) =>
				matchesQuery([entryTitle(e), e.display, e.projectName, rowProject(e), e.sessionId], query, options)
			);

			// If deep search has run, also include sessions that matched full content
			if (deepSearchResults !== null) {
					const metaIds = new Set(entries.map(entryKey));
					const deepOnly = allEntries.filter(
						(e) => matchesProvider(e, $providerFilter) && deepSearchResults!.has(entryKey(e)) && !metaIds.has(entryKey(e))
					);
				entries = [...entries, ...deepOnly];
			}
		} else if (deepSearchResults !== null) {
			// No text query but deep search ran — show all deep search hits
				entries = allEntries.filter((e) => matchesProvider(e, $providerFilter) && deepSearchResults!.has(entryKey(e)));
		}

		const since = periodStart(period);
		return entries.filter((e) => e.timestamp >= since).sort((a, b) =>
			sortOrder === 'newest' ? b.timestamp - a.timestamp : a.timestamp - b.timestamp
		);
	});

	// ── Grouping ─────────────────────────────────────────────────────
	let groups = $derived.by(() => {
		if (!groupByProject) return null;

		// A project is the git repository, so its worktrees share a group.
		type Group = {
			project: string;
			projectName: string;
			entries: HistoryEntry[];
			meta: Map<string, TreeRowMeta> | null;
			trees: number;
		};
		const map = new Map<string, Group>();
		for (const entry of filtered) {
			const key = projectKey(entry);
			if (!map.has(key)) {
				map.set(key, { project: key, projectName: entry.repoRoot ? projectLabel(key) : entry.projectName, entries: [], meta: null, trees: 0 });
			}
			map.get(key)!.entries.push(entry);
		}
		const out = [...map.values()];
		if (byTree) {
			for (const g of out) {
				const arranged = arrangeByTree(g.entries, sortOrder);
				g.entries = arranged.entries;
				g.meta = arranged.meta;
				g.trees = arranged.trees;
			}
		}
		return out;
	});

	// Running-offset array so entry animations share a single index namespace
	// when grouped by project. Each group's starting index is the cumulative
	// count of everything before it. Group header is at `offset + 0`; inner
	// rows continue from `offset + 1`. Collapsed groups skip row contributions.
	let groupOffsets = $derived.by(() => {
		if (!groups) return [] as number[];
		const offsets: number[] = [];
		let acc = 0;
		for (const g of groups) {
			offsets.push(acc);
			const rowCount = collapsedProjects.has(g.project) ? 0 : g.entries.length;
			acc += 1 + rowCount;
		}
		return offsets;
	});

	// A new filter, sort or grouping starts again from the first page.
	// Not a refetch of the same list, and not the tab coming back.
	let pagedFor: string | null = null;
	$effect(() => {
		const view = JSON.stringify([query, period, caseSensitive, wholeWord, sortOrder, groupByProject, byTree, $providerFilter]);
		if (pagedFor !== null && pagedFor !== view) {
			visibleRows = PAGE_ROWS;
			restoreTop = 0;
			if (listArea) listArea.scrollTop = 0;
		}
		pagedFor = view;
	});

	let shownFlat = $derived(filtered.slice(0, visibleRows));

	// Groups cut so that all groups together draw at most `visibleRows` rows.
	let shownGroups = $derived.by(() => {
		if (!groups) return null;
		let left = visibleRows;
		const out: typeof groups = [];
		for (const g of groups) {
			if (left <= 0) break;
			const take = collapsedProjects.has(g.project) ? 0 : Math.min(g.entries.length, left);
			out.push({ ...g, entries: g.entries.slice(0, take) });
			left -= take;
		}
		return out;
	});

	let moreRows = $derived(
		groups
			? groups.reduce((n, g) => n + (collapsedProjects.has(g.project) ? 0 : g.entries.length), 0) > visibleRows
			: filtered.length > visibleRows
	);

	/** Draw the next page when `node` (below the last row) comes into view. */
	function loadMore(node: HTMLElement) {
		const observer = new IntersectionObserver(
			(entries) => {
				if (entries.some((e) => e.isIntersecting)) visibleRows += PAGE_ROWS;
			},
			{ rootMargin: '400px' }
		);
		observer.observe(node);
		return { destroy: () => observer.disconnect() };
	}

	// ── Collapse state ───────────────────────────────────────────────
	$effect(() => {
		if (!groupByProject) collapsedProjects = new Set();
	});

	let allCollapsed = $derived(
		groups !== null && groups.length > 0 && groups.every((g) => collapsedProjects.has(g.project))
	);

	function toggleProjectCollapse(project: string) {
		const next = new Set(collapsedProjects);
		if (next.has(project)) {
			next.delete(project);
		} else {
			next.add(project);
		}
		collapsedProjects = next;
	}

	// ── Narrowing (search and period) ────────────────────────────────
	let narrowed = $derived(!!query.trim() || period !== 'any');
	let periodLabel = $derived(HISTORY_PERIODS.find((option) => option.id === period)?.phrase ?? '');
	let noMatchText = $derived(
		query.trim() ? `Nothing matches “${query.trim()}”${periodLabel ? ` ${periodLabel}` : ''}.` : `No sessions ${periodLabel}.`
	);
	let noMatchHint = $derived.by(() => {
		if (!query.trim()) return undefined;
		const limits = [
			period !== 'any' && 'the period',
			$providerFilter !== 'all' && `the ${providerFilterLabel($providerFilter)} filter`,
			caseSensitive && 'match case',
			wholeWord && 'whole word'
		].filter(Boolean);
		return limits.length > 0 ? `Also limited by ${limits.join(', ')}.` : 'Titles, prompts, projects and conversations were searched.';
	});

	function clearNarrowing() {
		if (query.trim()) query = '';
		else period = 'any';
	}

	// ── Keys ─────────────────────────────────────────────────────────
	const rowElements = () => [...(listArea?.querySelectorAll<HTMLElement>('.session-row') ?? [])];

	function handleSearchKey(event: KeyboardEvent) {
		if (isComposing(event)) return;
		if (event.key === 'ArrowDown') {
			event.preventDefault();
			rowElements()[0]?.focus();
		} else if (event.key === 'Enter' && query.trim()) {
			rowElements()[0]?.click();
		} else if (event.key === 'Escape' && query) {
			event.preventDefault();
			query = '';
		}
	}

	function handleListKey(event: KeyboardEvent) {
		if (event.metaKey || event.ctrlKey || event.altKey) return;
		const step = event.key === 'ArrowDown' || event.key === 'j' ? 1 : event.key === 'ArrowUp' || event.key === 'k' ? -1 : 0;
		if (!step) return;
		const rows = rowElements();
		const at = rows.indexOf(document.activeElement as HTMLElement);
		if (at < 0) return;
		event.preventDefault();
		if (at + step < 0) document.querySelector<HTMLInputElement>('[data-find-input]')?.focus();
		else rows[at + step]?.focus();
	}

	// ── Actions ──────────────────────────────────────────────────────
	async function handleSelectEntry(entry: HistoryEntry) {
		const requestId = ++conversationRequestId;
		selectedEntry = entry;
		conversation = null;
		conversationError = null;
		// The transcript is gone: the overlay shows the kept summary instead.
		if (isSourceGone(entry)) return;
		await loadPreviewConversation(entry, () => requestId === conversationRequestId, (conv) => {
			conversation = conv;
		}, undefined, (message) => {
			conversationError = message;
		});
	}

	function handleCloseConversation() {
		selectedEntry = null;
		conversation = null;
	}

	// ── Helpers ──────────────────────────────────────────────────────

	/** Wrap the query phrase (else its words) in `text` with <mark> tags.
	 * Honors the current caseSensitive + wholeWord toggle state. */
	function highlight(text: string, kw: string): string {
		return markParts(text, kw, { caseSensitive, wholeWord })
			.map((part) => (part.hit ? `<mark>${escapeHtml(part.text)}</mark>` : escapeHtml(part.text)))
			.join('');
	}

	function escapeHtml(s: string): string {
		return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
	}

	function relativeTime(ms: number): string {
		const diff = Date.now() - ms;
		const mins = Math.floor(diff / 60_000);
		if (mins < 1) return 'just now';
		if (mins < 60) return `${mins}m ago`;
		const hours = Math.floor(mins / 60);
		if (hours < 24) return `${hours}h ago`;
		const days = Math.floor(hours / 24);
		if (days === 1) return 'yesterday';
		if (days < 7) return `${days}d ago`;
		return new Date(ms).toLocaleDateString();
	}

</script>

<!-- ── Search bar & controls ──────────────────────────────────────── -->
<div class="history-container">
	<div class="controls">
		<div class="section-header" in:flyIn|global={{ index: 0, duration: 350, stride: 25 }}>
			<span class="section-title">SESSION HISTORY</span>
			<span class="section-count">{narrowed && !loading ? `${filtered.length} of ` : ''}{allEntries.length}</span>
			{#if deepSearching}
				<span class="search-state" role="status">Searching conversations…</span>
			{:else if deepSearchError}
				<span class="search-state failed" role="alert" title={deepSearchError}>Conversations could not be searched. Titles and prompts only.</span>
			{/if}
		</div>

		<div class="search-row" in:flyIn|global={{ index: 1, duration: 350, stride: 25 }}>
			<input
				class="search-input"
				type="text"
				placeholder="Search sessions..."
				aria-label="Search sessions"
				data-find-input
				bind:value={query}
				onkeydown={handleSearchKey}
			/>
			<div class="match-toggle" role="group" aria-label="Search match options">
				<button
					class="match-btn"
					class:active={caseSensitive}
					onclick={() => (caseSensitive = !caseSensitive)}
					title="Match case"
					aria-pressed={caseSensitive}
				>Aa</button>
				<button
					class="match-btn"
					class:active={wholeWord}
					onclick={() => (wholeWord = !wholeWord)}
					title="Match whole word"
					aria-pressed={wholeWord}
				>W</button>
			</div>
		</div>

		<div class="options-row" in:flyIn|global={{ index: 2, duration: 350, stride: 25 }}>
			<div class="sort-group">
				<button
					class="option-btn"
					class:active={sortOrder === 'newest'}
					onclick={() => (sortOrder = 'newest')}
				>NEWEST</button>
				<button
					class="option-btn"
					class:active={sortOrder === 'oldest'}
					onclick={() => (sortOrder = 'oldest')}
				>OLDEST</button>
			</div>

			<div class="sort-group">
				<button
					class="option-btn"
					class:active={!groupByProject}
					onclick={() => { groupByProject = false; byTree = false; }}
				>FLAT</button>
				<button
					class="option-btn"
					class:active={groupByProject && !byTree}
					onclick={() => { groupByProject = true; byTree = false; }}
				>BY PROJECT</button>
				<button
					class="option-btn"
					class:active={byTree}
					title="Within each project, sessions that launched or messaged each other, as a tree"
					onclick={() => { groupByProject = true; byTree = true; }}
				>BY TREE</button>
			</div>

			<div class="sort-group" role="group" aria-label="Period">
				{#each HISTORY_PERIODS as option (option.id)}
					<button
						class="option-btn"
						class:active={period === option.id}
						aria-pressed={period === option.id}
						onclick={() => (period = option.id)}
					>{option.label}</button>
				{/each}
			</div>

			{#if groupByProject}
			<div class="sort-group">
				<button class="option-btn" onclick={() => {
					if (allCollapsed) {
						collapsedProjects = new Set();
					} else {
						collapsedProjects = new Set(groups!.map(g => g.project));
					}
				}}>
					{allCollapsed ? 'EXPAND ALL' : 'COLLAPSE ALL'}
				</button>
			</div>
			{/if}
		</div>
	</div>

	<!-- ── List ──────────────────────────────────────────────────── -->
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div class="list-area" bind:this={listArea} onscroll={handleListScroll} onwheel={takeOver} ontouchmove={takeOver} onpointerdown={takeOver} onkeydown={(event) => { takeOver(); handleListKey(event); }}>
		{#if loading}
			<div class="state-msg">Loading history...</div>
		{:else if error}
			<div class="state-msg error">Error: {error}</div>
		{:else if filtered.length === 0}
			{#if narrowed && deepSearching}
				<div class="state-msg">Searching conversations...</div>
			{:else if narrowed}
				<NoMatches text={noMatchText} hint={noMatchHint} clearLabel={query.trim() ? 'Clear search' : 'Show any time'} onclear={clearNarrowing} />
			{:else}
				<div class="state-msg">{$providerFilter === 'all' ? 'No past sessions yet.' : `No past ${providerFilterLabel($providerFilter)} sessions.`}</div>
			{/if}
		{:else if groupByProject && shownGroups}
			{#each shownGroups as group, gi (group.project)}
				{@const baseIdx = (groupOffsets[gi] ?? 0) + 3}
				<div class="project-group" in:flyIn|global={{ index: baseIdx, duration: 350, stride: 25 }}>
					<!-- svelte-ignore a11y_click_events_have_key_events -->
					<!-- svelte-ignore a11y_no_static_element_interactions -->
					<div
						class="group-header"
						onclick={() => toggleProjectCollapse(group.project)}
						onkeydown={(event) => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); toggleProjectCollapse(group.project); } }}
						aria-expanded={!collapsedProjects.has(group.project)}
						role="button"
						tabindex="0"
						aria-label={collapsedProjects.has(group.project) ? 'Expand group' : 'Collapse group'}
					>
						<span class="collapse-toggle chevron-mark" class:closed={collapsedProjects.has(group.project)} aria-hidden="true"><Icon name="chevron" /></span>
						<span class="group-name">{group.projectName}</span>
						<span class="group-count">{groups?.[gi]?.entries.length ?? group.entries.length}{#if byTree && group.trees > 0}<span class="group-trees">&nbsp;· {group.trees} {group.trees === 1 ? 'tree' : 'trees'}</span>{/if}</span>
					</div>
					{#if !collapsedProjects.has(group.project)}
						{#each group.entries as entry, i (entryKey(entry))}
							{@const snippet = query.trim() ? (deepSearchResults?.get(entryKey(entry)) ?? null) : null}
							{@const tm = group.meta?.get(entryKey(entry)) ?? null}
							{@const nextTm = group.entries[i + 1] ? (group.meta?.get(entryKey(group.entries[i + 1])) ?? null) : null}
							{#if tm?.treeHeader}
								<div class="tree-header"><span class="tree-label">TREE</span>&nbsp;· {tm.treeHeader.shown < tm.treeHeader.size ? `${tm.treeHeader.shown} of ${tm.treeHeader.size} sessions shown` : `${tm.treeHeader.size} sessions`} · {relativeTime(tm.treeHeader.timestamp)}</div>
							{:else if tm?.ownHeader}
								<div class="tree-header"><span class="tree-label">ON THEIR OWN</span> · {tm.ownHeader}</div>
							{/if}
							<button
								class="session-row session-row-grid"
								class:has-snippet={!!snippet}
								class:tree-child={!!tm?.connector}
								class:tree-row={!!tm && (tm.depth > 0 || (nextTm?.depth ?? 0) > 0)}
								onclick={() => handleSelectEntry(entry)}
								in:flyIn|global={{ index: baseIdx + 1 + i, duration: 350, stride: 25 }}
							>
								{#if tm}<TreeRails depth={tm.depth} last={tm.last} rails={tm.rails} base={46} step={20} reach={11} mid={21} gap={6} opens={tm.depth === 0 && (nextTm?.depth ?? 0) > 0 ? 32 : false} inferred={tm.inferred} />{/if}
								<span class="row-number">{tm ? (tm.number ?? '') : i + 1}</span>
								<span class="row-prompt">
									{#if tm?.connector}<span class="tree-indent" style:width="{tm.depth * 20}px" aria-hidden="true"></span>{#if tm.relation}<span class="tree-relation" class:inferred={tm.inferred} title={tm.inferred ? 'Matched, not recorded' : undefined}>{tm.inferred ? 'INFERRED' : tm.relation.toUpperCase()}</span>{/if}{/if}
									{#if entryTitle(entry)}<span class="row-title">{@html highlight(entryTitle(entry), query)}</span>{/if}
									<span class="row-display">{@html highlight((snippet ?? entry.display) || (isSourceGone(entry) ? PROMPT_NOT_KEPT : '(no prompt)'), query)}</span>
									{#if entry.worktree}<span class="row-worktree" title={`Worktree: ${entry.project}`}>{entry.worktree}</span>{/if}
									{#if tm?.partOf}<span class="row-worktree" title={query.trim() ? 'The search hides the other sessions of its tree' : 'The other sessions of its tree are in other projects or not in History'}>in a tree of {tm.partOf}</span>{/if}
								</span>
								<span class="row-badge-slot"><ReviewMark sessionKey={entryKey(entry)} as="span" />{#if activeSessionIds.has(entryKey(entry))}<span class="active-badge">ACTIVE</span>{/if}{#if isSourceGone(entry)}<span class="gone-badge">{SOURCE_GONE_BADGE}</span>{/if}<ProviderBadge provider={entry.provider} surface={entry.surface} compact /></span>
								<span class="row-time">{relativeTime(entry.timestamp)}</span>
							</button>
						{/each}
					{/if}
				</div>
			{/each}
		{:else}
			{#each shownFlat as entry, i (entryKey(entry))}
				{@const snippet = query.trim() ? (deepSearchResults?.get(entryKey(entry)) ?? null) : null}
				<button
					class="session-row session-row-flat"
					class:has-snippet={!!snippet}
					onclick={() => handleSelectEntry(entry)}
					in:flyIn|global={{ index: i + 3, duration: 350, stride: 25 }}
				>
					<span class="row-number">{i + 1}</span>
					<div class="row-content">
						<div class="row-top-grid">
							<span class="row-project" title={entry.project}>{rowProject(entry)}</span>
								<span class="row-badge-slot"><ReviewMark sessionKey={entryKey(entry)} as="span" />{#if activeSessionIds.has(entryKey(entry))}<span class="active-badge">ACTIVE</span>{/if}{#if isSourceGone(entry)}<span class="gone-badge">{SOURCE_GONE_BADGE}</span>{/if}<ProviderBadge provider={entry.provider} surface={entry.surface} compact /></span>
							<span class="row-time">{relativeTime(entry.timestamp)}</span>
						</div>
						<span class="row-prompt">
							{#if entryTitle(entry)}<span class="row-title">{@html highlight(entryTitle(entry), query)}</span>{/if}
							<span class="row-display">{@html highlight((snippet ?? entry.display) || (isSourceGone(entry) ? PROMPT_NOT_KEPT : '(no prompt)'), query)}</span>
						</span>
					</div>
				</button>
			{/each}
		{/if}
		{#if moreRows && !loading && !error}
			{#key visibleRows}<div class="load-more" use:loadMore aria-hidden="true"></div>{/key}
		{/if}

	</div>
</div>

<!-- ── Conversation overlay ───────────────────────────────────────── -->
{#if selectedEntry && isSourceGone(selectedEntry)}
	<HistoryGoneOverlay entry={selectedEntry} formatTime={relativeTime} onclose={handleCloseConversation} />
{:else if selectedEntry}
	<HistoryCardOverlay
		entry={selectedEntry}
		{conversation}
		loadError={conversationError}
		onretry={() => { if (selectedEntry) void handleSelectEntry(selectedEntry); }}
		searchQuery={query.trim() && deepSearchResults?.has(entryKey(selectedEntry)) ? query.trim() : undefined}
		onclose={handleCloseConversation}
		onconversation={(conv) => {
			if (acceptsConversation(selectedEntry, conv)) conversation = conv;
		}}
	/>
{/if}

<style>
	.load-more {
		height: 1px;
	}

	.history-container {
		display: flex;
		flex-direction: column;
		height: 100%;
		overflow: hidden;
	}

	.controls {
		flex-shrink: 0;
		padding: 0 0 var(--space-md);
		display: flex;
		flex-direction: column;
		gap: var(--space-sm);
		border-bottom: 1px solid var(--border-default);
	}

	.controls .section-header {
		margin-bottom: var(--space-sm);
	}

	.search-row {
		display: flex;
		align-items: stretch;
		gap: var(--space-sm);
	}

	.search-input {
		flex: 1;
		min-width: 0;
		background: var(--bg-elevated);
		border: 1px solid var(--border-default);
		color: var(--text-primary);
		font-family: var(--font-mono);
		font-size: 13px;
		padding: var(--space-sm) var(--space-md);
		outline: none;
		box-sizing: border-box;
	}

	.match-toggle {
		display: flex;
		border: 1px solid var(--border-default);
		flex-shrink: 0;
	}

	.match-btn {
		font-family: var(--font-pixel);
		font-size: 11px;
		letter-spacing: 0.08em;
		width: 35.5px;
		height: 35.5px;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 0;
		background: transparent;
		border: none;
		color: var(--text-muted);
		cursor: pointer;
		text-transform: uppercase;
	}

	.match-btn:hover {
		color: var(--text-primary);
		background: rgba(255, 255, 255, 0.08);
	}

	.match-btn.active {
		background: rgba(255, 255, 255, 0.1);
		color: var(--text-primary);
	}

	.search-input:focus {
		border-color: var(--border-focus);
	}

	.search-input::placeholder {
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.options-row {
		display: flex;
		gap: var(--space-md);
	}




	.list-area {
		flex: 1;
		overflow-y: auto;
		padding: var(--space-md) 0;
		display: flex;
		flex-direction: column;
		gap: var(--space-xs);
	}

	.state-msg {
		font-family: var(--font-mono);
		font-size: 13px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
		padding: var(--space-xl) 0;
		text-align: center;
	}

	.state-msg.error {
		color: var(--accent-red);
	}

	.session-row {
		flex-shrink: 0;
		width: 100%;
		text-align: left;
		background: var(--bg-card);
		border: 1px solid var(--border-muted);
		padding: 10px var(--space-md);
		cursor: pointer;
		display: flex;
		flex-direction: row;
		align-items: flex-start;
		gap: var(--space-md);
		transition: border-color var(--transition-fast), background-color var(--transition-fast);
	}

	.session-row:hover {
		border-color: var(--border-default);
		background: var(--bg-card-hover);
	}

	.session-row-grid {
		display: grid;
		grid-template-columns: auto minmax(0, 1fr) auto minmax(70px, auto);
		align-items: baseline;
		overflow: hidden;
	}

	.session-row-grid .row-time {
		text-align: right;
	}

	.row-top-grid {
		display: grid;
		grid-template-columns: 1fr auto minmax(70px, auto);
		align-items: baseline;
		gap: var(--space-md);
	}

	.row-top-grid .row-time {
		text-align: right;
	}

	/* The harness badge stays rightmost, in one place on every row; status
	   badges (ACTIVE, TRANSCRIPT REMOVED) grow leftward from it. */
	.row-badge-slot {
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 4px;
		min-width: 55px;
	}

	.row-project {
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-secondary);
	}

	.row-time {
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
	}

	.active-badge {
		font-family: var(--font-pixel);
		font-size: 9px;
		color: var(--accent-green);
		background: color-mix(in srgb, var(--accent-green) 10%, transparent);
		display: inline-flex;
		align-items: center;
		height: 16px;
		padding: 0 5px;
		border: 1px solid color-mix(in srgb, var(--accent-green) 30%, transparent);
		letter-spacing: 0.08em;
		line-height: 1;
		text-transform: uppercase;
		flex-shrink: 0;
	}

	.gone-badge {
		font-family: var(--font-pixel);
		font-size: 9px;
		color: var(--text-muted);
		display: inline-flex;
		align-items: center;
		height: 16px;
		padding: 0 5px;
		border: 1px solid var(--border-default);
		letter-spacing: 0.08em;
		line-height: 1;
		text-transform: uppercase;
		white-space: nowrap;
		flex-shrink: 0;
	}

	.row-prompt {
		font-family: var(--font-sans);
		font-size: 14px;
		color: var(--text-secondary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.row-title {
		font-weight: 500;
		color: var(--text-primary);
		margin-right: var(--space-sm);
	}

	.row-display {
		color: var(--text-body);
	}

	/* Beside a title, the prompt is the second thing to read. */
	.row-title + .row-display {
		color: var(--text-muted);
	}

	/* When a deep-search snippet is shown, allow it to wrap for readability */
	.session-row.has-snippet .row-prompt {
		white-space: normal;
		display: -webkit-box;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		-webkit-box-orient: vertical;
	}

	/* Keyword highlight inside session rows */
	.row-prompt :global(mark) {
		background: rgba(255, 255, 255, 0.16);
		color: var(--text-primary);
	}

	.project-group {
		display: flex;
		flex-direction: column;
		gap: var(--space-xs);
		margin-bottom: var(--space-xl);
	}

	.group-header {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		padding-bottom: var(--space-sm);
		border-bottom: 1px solid var(--border-default);
		margin-bottom: var(--space-sm);
	}

	.group-name {
		font-family: var(--font-sans);
		font-size: 15px;
		font-weight: 600;
		color: var(--text-primary);
	}

	.group-count {
		font-family: var(--font-mono);
		font-size: 13px;
		color: var(--text-muted);
	}

	/* ── BY TREE ── */
	.tree-header {
		font-family: var(--font-mono);
		font-size: 11px;
		letter-spacing: 0.06em;
		color: var(--text-muted);
		padding: var(--space-sm) var(--space-xs) var(--space-xs);
	}

	.tree-label {
		color: var(--text-secondary);
	}

	.tree-indent {
		display: inline-block;
	}

	/* Tree lines (TreeRails) reach into the gap between rows. */
	.session-row.tree-row {
		position: relative;
		overflow: visible;
	}

	.tree-relation {
		font-size: 9px;
		letter-spacing: 0.08em;
		color: var(--text-description);
		border: 1px solid var(--border-default);
		padding: 0 5px;
		margin-right: var(--space-sm);
		vertical-align: 1px;
	}

	.tree-relation.inferred {
		border-style: dashed;
		color: var(--text-muted);
	}

	.row-worktree {
		font-size: 11px;
		color: var(--text-secondary);
		border: 1px solid var(--border-default);
		padding: 0 6px;
		margin-left: var(--space-sm);
	}

	.search-state {
		font-size: 12px;
		color: var(--text-secondary);
	}

	.search-state.failed {
		color: var(--accent-red);
	}

	.group-header {
		cursor: pointer;
	}

	.group-header:hover .group-name {
		color: var(--text-primary);
	}






	.row-number {
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		line-height: 1.6;
		flex-shrink: 0;
		min-width: 1.5em;
		text-align: right;
		user-select: none;
	}

	.row-content {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: var(--space-xs);
	}

</style>
