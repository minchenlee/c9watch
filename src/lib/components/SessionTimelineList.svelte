<script lang="ts">
	// The session timeline as a list (owner's redesign, 2026-12-05): one
	// block per turn, headed by the prompt; the turn's calls in time order,
	// runs of the same tool merged; the waits between turns as dividers; an
	// overview strip on top where waits take a fixed small width. The model
	// is `buildTimelineList` (`$lib/timeline-list`); the inspector stays in
	// the side column (`onInspect`).
	import { tick, untrack } from 'svelte';
	import { SvelteSet } from 'svelte/reactivity';
	import Icon from '$lib/components/ui/Icon.svelte';
	import { formatActivityDuration } from '$lib/activity-utils';
	import { countLabel, formatTimelineTime, type TimelineCategory, type TimelineEvent } from '$lib/timeline';
	import { buildTimelineList, rowBar, turnRows, type TimelineListRow, type TimelineTurnBlock } from '$lib/timeline-list';

	interface Props {
		events: TimelineEvent[];
		/** Prompt text by the prompt's timestamp, from the conversation. */
		prompts?: ReadonlyMap<string, string> | null;
		onInspect?: (event: TimelineEvent | null) => void;
		/** Select this event and scroll to it (the review card's "show"). */
		focusId?: string | null;
		/** Events the review card flags, by id, with the flag's title: marked
		 *  ▲, and a run that holds one is shown call by call. */
		marked?: ReadonlyMap<string, string> | null;
	}

	let { events, prompts = null, onInspect, focusId = null, marked = null }: Props = $props();

	/** Rows a turn shows before "Show all". */
	const ROWS_SHOWN = 40;
	/** At most this many turns with a failure start open. */
	const FAILED_TURNS_OPEN = 5;
	/** A wait shorter than this gets no divider text of its own in the strip. */
	const STRIP_WAIT_MIN_MS = 60_000;

	const FILTERS: Array<{ id: TimelineCategory; label: string }> = [
		{ id: 'command', label: 'Commands' },
		{ id: 'tool', label: 'Reads & tools' },
		{ id: 'file', label: 'Edits' },
		{ id: 'agent', label: 'Subagents' }
	];

	let category = $state<TimelineCategory | null>(null);
	let errorsOnly = $state(false);
	let query = $state('');
	let selectedId = $state<string | null>(null);
	const expanded = new SvelteSet<string>();
	const collapsed = new SvelteSet<string>();
	const showingAll = new SvelteSet<string>();
	const openRuns = new SvelteSet<string>();
	let listElement = $state<HTMLDivElement>();

	let counts = $derived.by(() => {
		const result: Record<string, number> = { all: 0, error: 0 };
		for (const event of events) {
			if (event.category === 'conversation' || event.category === 'wait') continue;
			result.all += 1;
			result[event.category] = (result[event.category] ?? 0) + 1;
			if (event.status === 'error') result.error += 1;
		}
		return result;
	});

	let filtering = $derived(category !== null || errorsOnly || query.trim().length > 0);

	let shown = $derived.by(() => {
		if (!filtering) return events;
		const needle = query.trim().toLowerCase();
		return events.filter((event) => {
			if (event.eventType === 'turn' || (event.category === 'wait' && event.waitReason !== 'question')) return true;
			if (category !== null && event.category !== category) return false;
			if (errorsOnly && event.status !== 'error') return false;
			if (!needle) return true;
			return [event.title, event.command ?? '', event.toolName ?? '', ...(event.files ?? [])].some((value) =>
				value.toLowerCase().includes(needle)
			);
		});
	});

	let list = $derived(buildTimelineList(shown, prompts, !filtering));
	let blocks = $derived(filtering ? list.blocks.filter((block) => block.rows.length > 0) : list.blocks);
	let lastId = $derived(list.blocks[list.blocks.length - 1]?.id ?? null);
	/** Open at first besides the last turn: the latest turns with a failure. */
	let openAtFirst = $derived(
		new Set(list.blocks.filter((block) => block.errorCount > 0).slice(-FAILED_TURNS_OPEN).map((block) => block.id))
	);
	let overview = $derived(buildTimelineList(events, null, false));
	let stripActiveMs = $derived(Math.max(1, overview.activeMs));
	let overviewText = $derived(
		[
			countLabel(overview.blocks.filter((block) => block.turn > 0).length, 'turn', 'turns'),
			`worked ${formatActivityDuration(overview.activeMs) || '0s'}`,
			overview.waitMs > 0 ? `waited for you ${formatActivityDuration(overview.waitMs)}` : ''
		]
			.filter(Boolean)
			.join(' · ')
	);

	function isOpen(block: TimelineTurnBlock): boolean {
		if (collapsed.has(block.id)) return false;
		return filtering || expanded.has(block.id) || block.id === lastId || block.open || openAtFirst.has(block.id);
	}

	function toggle(block: TimelineTurnBlock) {
		if (isOpen(block)) {
			expanded.delete(block.id);
			collapsed.add(block.id);
		} else {
			collapsed.delete(block.id);
			expanded.add(block.id);
		}
	}

	async function jumpTo(block: TimelineTurnBlock) {
		collapsed.delete(block.id);
		expanded.add(block.id);
		await tick();
		listElement?.querySelector(`[data-block="${block.id}"]`)?.scrollIntoView({ block: 'start', behavior: 'smooth' });
	}

	// A run that holds a flagged call is never folded: the flag must show.
	$effect(() => {
		const flagged = marked;
		if (!flagged || flagged.size === 0) return;
		for (const block of list.blocks) {
			for (const row of block.rows) {
				if (row.events.length > 1 && row.events.some((event) => flagged.has(event.id))) untrack(() => openRuns.add(row.id));
			}
		}
	});

	/** Selects the next (`delta` 1) or previous (-1) call shown, opening
	 *  folded runs and turns on the way (j/k in the REVIEW tab). */
	export async function step(delta: number) {
		const order: TimelineEvent[] = [];
		for (const block of blocks) for (const row of block.rows) for (const event of row.events) order.push(event);
		if (order.length === 0) return;
		const index = order.findIndex((event) => event.id === selectedId);
		const next = order[index < 0 ? (delta > 0 ? 0 : order.length - 1) : Math.min(order.length - 1, Math.max(0, index + delta))];
		if (next) await focusEvent(next.id);
	}

	// The inspector shows the selected call as the latest activity has it:
	// a running call that ends shows its result without a new click.
	$effect(() => {
		const id = selectedId;
		if (id === null) return;
		const current = events.find((event) => event.id === id) ?? null;
		untrack(() => onInspect?.(current));
	});

	// Open the turn that holds `focusId`, select the event and show it.
	$effect(() => {
		const id = focusId;
		if (!id) return;
		untrack(() => void focusEvent(id));
	});

	async function focusEvent(id: string) {
		const block = list.blocks.find((candidate) => candidate.rows.some((row) => row.events.some((event) => event.id === id)));
		if (!block) return;
		const index = block.rows.findIndex((row) => row.events.some((event) => event.id === id));
		const row = block.rows[index];
		const event = row.events.find((candidate) => candidate.id === id)!;
		collapsed.delete(block.id);
		expanded.add(block.id);
		if (row.events.length > 1) openRuns.add(row.id);
		if (index >= ROWS_SHOWN) showingAll.add(block.id);
		selectEvent(event);
		await tick();
		listElement?.querySelector(`[data-event="${id}"]`)?.scrollIntoView({ block: 'center' });
	}

	function select(row: TimelineListRow) {
		if (row.events.length > 1 && !openRuns.has(row.id)) {
			openRuns.add(row.id);
			return;
		}
		selectEvent(row.events[0]);
	}

	function selectEvent(event: TimelineEvent) {
		selectedId = event.id;
		onInspect?.(event);
	}

	function clearFilters() {
		category = null;
		errorsOnly = false;
		query = '';
	}

	function duration(value: number | undefined): string {
		return value === undefined ? '—' : formatActivityDuration(value) || '0s';
	}

	function statusText(row: { status: string }): string {
		if (row.status === 'error') return 'failed';
		if (row.status === 'running') return 'running';
		if (row.status === 'pending') return 'no result';
		if (row.status === 'interrupted') return 'interrupted';
		return '';
	}

	function stripFlex(block: TimelineTurnBlock): number {
		const active = block.durationMs ?? Math.max(0, block.endMs - block.startMs);
		return Math.max(0.6, (active / stripActiveMs) * 100);
	}

	function rowsOf(block: TimelineTurnBlock): TimelineListRow[] {
		return showingAll.has(block.id) || filtering ? block.rows : block.rows.slice(0, ROWS_SHOWN);
	}

	function handleKeydown(event: KeyboardEvent) {
		if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
		const target = event.target as HTMLElement | null;
		if (!target?.closest('.row')) return;
		const rows = Array.from(listElement?.querySelectorAll<HTMLButtonElement>('button.row') ?? []);
		const index = rows.indexOf(target.closest('button.row') as HTMLButtonElement);
		const next = rows[index + (event.key === 'ArrowDown' ? 1 : -1)];
		if (!next) return;
		event.preventDefault();
		next.focus();
	}
</script>

<section class="list-shell timeline-shell" aria-label="Session activity timeline">
	<div class="overview" aria-label="Turns at a glance">
		<div class="overview-legend">
			<span>{overviewText}</span>
			<span class="legend-hint">Width is time worked; waits are shrunk</span>
		</div>
		<div class="strip">
			{#each overview.blocks as block (block.id)}
				{#if block.waitBeforeMs !== undefined && block.waitBeforeMs >= STRIP_WAIT_MIN_MS}
					<span class="strip-wait" title={`Waited for you ${formatActivityDuration(block.waitBeforeMs)}`}>{formatActivityDuration(block.waitBeforeMs).split(' ')[0]}</span>
				{/if}
				<button
					type="button"
					class="strip-turn"
					class:has-error={block.errorCount > 0}
					class:running={block.status === 'running'}
					style={`flex-grow:${stripFlex(block)}`}
					title={`${block.turn === 0 ? 'Before the first prompt' : `Turn ${block.turn}`} · ${duration(block.durationMs)}${block.errorCount ? ` · ${countLabel(block.errorCount, 'failure', 'failures')}` : ''}`}
					onclick={() => jumpTo(block)}
				>
					<span>{block.turn === 0 ? '·' : `T${block.turn}`}</span>
					{#each block.rows.filter((row) => row.status === 'error') as row (row.id)}
						<i class="strip-error" style={`left:${rowBar(row, block).left * 100}%`}></i>
					{/each}
				</button>
			{/each}
		</div>
	</div>

	<div class="filters" role="group" aria-label="Timeline filters">
		<button type="button" class:active={category === null && !errorsOnly} aria-pressed={category === null && !errorsOnly} onclick={clearFilters}>All <i>{counts.all}</i></button>
		{#each FILTERS as filter (filter.id)}
			{#if counts[filter.id]}
				<button
					type="button"
					class:active={category === filter.id}
					aria-pressed={category === filter.id}
					onclick={() => (category = category === filter.id ? null : filter.id)}
				>{filter.label} <i>{counts[filter.id]}</i></button>
			{/if}
		{/each}
		<button
			type="button"
			class="errors"
			class:active={errorsOnly}
			aria-pressed={errorsOnly}
			disabled={counts.error === 0}
			onclick={() => (errorsOnly = !errorsOnly)}
		>Failed only <i>{counts.error}</i></button>
		<label class="search">
			<span class="sr-only">Search the timeline</span>
			<input bind:value={query} type="search" placeholder="Search commands, files, tools…" />
		</label>
	</div>

	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div class="list" bind:this={listElement} onkeydown={handleKeydown}>
		{#if blocks.length === 0}
			<div class="empty" role="status">
				<span>Nothing matches the filters.</span>
				<button type="button" onclick={clearFilters}>Clear filters</button>
			</div>
		{/if}
		{#each blocks as block (block.id)}
			{#if block.waitBeforeMs !== undefined && !filtering}
				<div class="wait-divider"><span>Waited for you {formatActivityDuration(block.waitBeforeMs) || '0s'}</span></div>
			{/if}
			<section class="turn" data-block={block.id} class:running={block.status === 'running'}>
				<button type="button" class="turn-head" aria-expanded={isOpen(block)} onclick={() => toggle(block)}>
					<span class="chevron-mark" class:closed={!isOpen(block)}><Icon name="chevron" size={10} /></span>
					<span class="turn-name">{block.turn === 0 ? 'Before the first prompt' : `Turn ${block.turn}`}</span>
					<span class="turn-prompt">{block.prompt ?? ''}</span>
					<span class="turn-facts">
						{formatTimelineTime(block.startMs, false)}
						· {block.status === 'running' ? 'running' : duration(block.durationMs)}
						· {countLabel(block.callCount, 'call', 'calls')}
						{#if block.errorCount > 0}· <b class="bad">{block.errorCount} failed</b>{/if}
						{#if block.status === 'interrupted'}· interrupted{/if}
						{#if block.costLabel}· {block.costLabel}{/if}
					</span>
				</button>
				{#if isOpen(block)}
					<div class="rows">
						{#each rowsOf(block) as row (row.id)}
							{@const bar = rowBar(row, block)}
							{#if row.events.length > 1 && openRuns.has(row.id)}
								{#each row.events as event (event.id)}
									{@const single = turnRows([event], false)[0]}
									<button type="button" data-event={event.id} class={`row status-${event.status}`} class:selected={selectedId === event.id} onclick={() => selectEvent(event)}>
										<span class="time">{formatTimelineTime(event.timestamp)}</span>
										<span class={`tag ${row.tone}`}>{row.tag}</span>
										<span class="label nested">{#if marked?.has(event.id)}<b class="flag-mark" title={marked.get(event.id)}>▲</b>{/if}{event.title}</span>
										<span class="bar" aria-hidden="true"><i style={`left:${rowBar(single, block).left * 100}%;width:${rowBar(single, block).width * 100}%`}></i></span>
										<span class="dur">{duration(event.durationMs)}</span>
									</button>
								{/each}
							{:else}
								<button
									type="button"
									data-event={row.events.length === 1 ? row.events[0].id : undefined}
									class={`row status-${row.status}`}
									class:selected={row.events.length === 1 && selectedId === row.id}
									aria-label={row.events.length > 1 ? `${row.label}, ${row.events.length} calls. Show each.` : undefined}
									onclick={() => select(row)}
								>
									<span class="time">{formatTimelineTime(row.startMs)}</span>
									<span class={`tag ${row.tone}`}>{row.tag}</span>
									<span class="label">{#if row.events.some((event) => marked?.has(event.id))}<b class="flag-mark" title={row.events.map((event) => marked?.get(event.id)).filter(Boolean).join('\n')}>▲</b>{/if}{row.label}{#if row.more}<small>{row.more}</small>{/if}{#if statusText(row)}<em>{statusText(row)}</em>{/if}</span>
									<span class="bar" aria-hidden="true"><i style={`left:${bar.left * 100}%;width:${bar.width * 100}%`}></i></span>
									<span class="dur">{duration(row.durationMs)}</span>
								</button>
							{/if}
						{/each}
						{#if !filtering && block.rows.length > ROWS_SHOWN && !showingAll.has(block.id)}
							<button type="button" class="more" onclick={() => showingAll.add(block.id)}>Show {block.rows.length - ROWS_SHOWN} more</button>
						{/if}
						{#if block.rows.length === 0}
							<div class="no-calls">No calls in this turn.</div>
						{/if}
					</div>
				{/if}
			</section>
		{/each}
		{#if list.waitAfterMs !== undefined && !filtering}
			<div class="wait-divider"><span>Waited for you {formatActivityDuration(list.waitAfterMs)}</span></div>
		{/if}
	</div>
</section>

<style>
	.flag-mark {
		margin-right: 6px;
		font-weight: 400;
		color: var(--accent-amber);
	}

	.list-shell {
		display: flex;
		flex-direction: column;
		height: 100%;
		min-height: 0;
		background: var(--bg-base);
		font-family: var(--font-mono);
	}

	.overview {
		padding: var(--space-md) var(--space-lg) var(--space-sm);
		border-bottom: 1px solid var(--border-default);
		background: var(--bg-card);
	}

	.overview-legend {
		display: flex;
		justify-content: space-between;
		gap: var(--space-md);
		margin-bottom: 6px;
		font-size: 11px;
		color: var(--text-secondary);
	}

	.legend-hint {
		color: var(--text-muted);
	}

	.strip {
		display: flex;
		gap: 3px;
		height: 24px;
	}

	.strip-turn {
		position: relative;
		flex-basis: 0;
		min-width: 6px;
		overflow: hidden;
		padding: 0 0 0 5px;
		border: 0;
		background: var(--bg-elevated);
		font-family: var(--font-mono);
		font-size: 10px;
		text-align: left;
		color: var(--text-muted);
		white-space: nowrap;
		cursor: pointer;
	}

	.strip-turn:hover,
	.strip-turn:focus-visible {
		color: var(--text-primary);
		box-shadow: inset 0 0 0 1px var(--border-focus);
	}

	.strip-turn.running {
		box-shadow: inset 0 -2px 0 var(--status-working);
	}

	.strip-error {
		position: absolute;
		top: 0;
		width: 2px;
		height: 100%;
		background: var(--accent-red);
	}

	.strip-wait {
		flex: none;
		display: flex;
		align-items: center;
		justify-content: center;
		width: 34px;
		font-size: 9px;
		color: var(--text-muted);
		background: repeating-linear-gradient(135deg, transparent 0 4px, rgba(255, 255, 255, 0.05) 4px 8px);
	}

	.filters {
		display: flex;
		flex-wrap: wrap;
		align-items: stretch;
		gap: 6px;
		padding: var(--space-sm) var(--space-lg);
		border-bottom: 1px solid var(--border-default);
	}

	.filters button {
		padding: 3px 9px;
		border: 1px solid var(--border-default);
		background: transparent;
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-secondary);
		cursor: pointer;
	}

	.filters button i {
		font-style: normal;
		color: var(--text-muted);
		margin-left: 3px;
	}

	.filters button:hover,
	.filters button.active {
		color: var(--text-primary);
		background: rgba(255, 255, 255, 0.08);
		border-color: var(--border-focus);
	}

	.filters button.errors {
		color: var(--accent-red);
		border-color: color-mix(in srgb, var(--accent-red) 40%, transparent);
	}

	.filters button.errors i {
		color: inherit;
	}

	.filters button.errors.active {
		background: color-mix(in srgb, var(--accent-red) 14%, transparent);
	}

	.filters button:disabled {
		opacity: 0.4;
		cursor: default;
	}

	.search {
		margin-left: auto;
		display: flex;
		min-width: 180px;
		border: 1px solid var(--border-default);
	}

	.search input {
		width: 100%;
		border: 0;
		outline: 0;
		padding: 0 var(--space-sm);
		background: transparent;
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-primary);
	}

	.list {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: var(--space-sm) var(--space-md) var(--space-xl);
	}

	.wait-divider {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		margin: 6px var(--space-sm);
		font-size: 11px;
		color: var(--text-muted);
	}

	.wait-divider::before,
	.wait-divider::after {
		content: '';
		flex: 1;
		border-top: 1px dashed var(--border-default);
	}

	.turn {
		margin: 6px 0;
		border: 1px solid var(--border-muted);
		background: var(--bg-card);
	}

	.turn.running {
		border-color: color-mix(in srgb, var(--status-working) 50%, transparent);
	}

	.turn-head {
		display: flex;
		width: 100%;
		align-items: baseline;
		gap: var(--space-md);
		padding: 8px 10px;
		border: 0;
		background: transparent;
		font-family: var(--font-mono);
		text-align: left;
		color: var(--text-primary);
		cursor: pointer;
	}

	.turn-head:hover {
		background: rgba(255, 255, 255, 0.03);
	}

	.turn-name {
		font-size: 12px;
		font-weight: 600;
		white-space: nowrap;
	}

	.turn-prompt {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		font-size: 12px;
		color: var(--text-secondary);
		white-space: nowrap;
		text-overflow: ellipsis;
	}

	.turn-facts {
		font-size: 11px;
		color: var(--text-muted);
		white-space: nowrap;
	}

	.bad {
		font-weight: 500;
		color: var(--accent-red);
	}

	.rows {
		padding: 0 0 6px;
	}

	.row {
		display: grid;
		grid-template-columns: 78px 72px minmax(0, 1fr) minmax(80px, 160px) 58px;
		align-items: center;
		gap: 10px;
		width: 100%;
		padding: 3px 10px 3px 30px;
		border: 0;
		background: transparent;
		font-family: var(--font-mono);
		font-size: 12px;
		text-align: left;
		color: var(--text-primary);
		cursor: pointer;
	}

	.row:hover,
	.row:focus-visible {
		background: rgba(255, 255, 255, 0.05);
		outline: none;
	}

	.row.selected {
		background: rgba(255, 255, 255, 0.07);
		box-shadow: inset 2px 0 0 var(--text-primary);
	}

	.time {
		font-size: 11px;
		color: var(--text-muted);
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}

	.tag {
		overflow: hidden;
		padding: 1px 4px;
		border: 1px solid var(--border-default);
		font-size: 9px;
		letter-spacing: 0.05em;
		text-align: center;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--text-secondary);
	}

	.tag.command { color: var(--status-input); border-color: color-mix(in srgb, var(--status-input) 35%, transparent); }
	.tag.tool { color: var(--status-working-text); border-color: color-mix(in srgb, var(--accent-purple) 35%, transparent); }
	.tag.file { color: var(--accent-blue-text); border-color: color-mix(in srgb, var(--accent-blue) 35%, transparent); }
	.tag.agent { color: var(--status-working-text); border-color: color-mix(in srgb, var(--status-working) 35%, transparent); }

	.label {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}

	.label.nested {
		padding-left: var(--space-md);
		color: var(--text-secondary);
	}

	.label small {
		margin-left: 8px;
		font-size: 11px;
		color: var(--text-muted);
	}

	.label em {
		margin-left: 8px;
		font-size: 10px;
		font-style: normal;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--text-muted);
	}

	.row.status-error .label,
	.row.status-error .label em,
	.row.status-error .dur {
		color: var(--accent-red);
	}

	.bar {
		position: relative;
		height: 6px;
		background: rgba(255, 255, 255, 0.04);
	}

	.bar i {
		position: absolute;
		top: 0;
		min-width: 2px;
		height: 100%;
		background: var(--text-muted);
	}

	.row.status-success .bar i { background: color-mix(in srgb, var(--accent-green) 60%, transparent); }
	.row.status-error .bar i { background: var(--accent-red); }
	.row.status-running .bar i { background: var(--status-working); }

	.dur {
		font-size: 11px;
		text-align: right;
		color: var(--text-secondary);
		font-variant-numeric: tabular-nums;
	}

	.more,
	.empty button {
		margin: 4px 0 0 30px;
		padding: 2px 8px;
		border: 1px solid var(--border-default);
		background: transparent;
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-secondary);
		cursor: pointer;
	}

	.no-calls {
		padding: 2px 30px 4px;
		font-size: 11px;
		color: var(--text-muted);
	}

	.empty {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		padding: var(--space-lg);
		font-size: 12px;
		color: var(--text-muted);
	}

	.empty button {
		margin: 0;
	}

	.sr-only {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip: rect(0 0 0 0);
		white-space: nowrap;
	}

	@media (max-width: 900px) {
		.row {
			grid-template-columns: 78px 64px minmax(0, 1fr) 54px;
		}

		.bar {
			display: none;
		}

		.legend-hint {
			display: none;
		}
	}
</style>
