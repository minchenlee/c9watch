<script lang="ts">
	import SubscriptionUsage from '$lib/components/SubscriptionUsage.svelte';
	import { onMount, untrack } from 'svelte';
	import { sortedSessions, applySessions, sessionsLoaded, initializeSessionListeners, visibleTopLevelSessionIds } from '$lib/stores/sessions';
	import { openSession, getSessions } from '$lib/api';
	import { SessionStatus } from '$lib/types';
	import { countStatusBuckets } from '$lib/status-utils';
	import { isStatusUncertain } from '$lib/harness-utils';
	import { sessionDisplayTitle } from '$lib/session-utils';
	import { pendingRequest } from '$lib/pending-request';
	import type { Session } from '$lib/types';
	import { invoke } from '$lib/data/commands';
	import { listen } from '$lib/data/platform';
	import { isDemoMode, loadDemoDataIfActive } from '$lib/demo';
	import { providerFilter } from '$lib/stores/provider-filter';
	import { canSessionAction, matchesProvider, providerFilterLabel, sessionKeyOf } from '$lib/provider';
	import ProviderFilter from '$lib/components/ProviderFilter.svelte';
	import ProviderBadge from '$lib/components/ProviderBadge.svelte';

	let sessions = $derived($sortedSessions.filter((session) => $visibleTopLevelSessionIds.has(sessionKeyOf(session))).filter((session) => matchesProvider(session, $providerFilter)));
	let summary = $derived(countStatusBuckets(sessions));
	let totalSessions = $derived(sessions.length);

	// Pixel grid state
	let trackWidth = $state(0);
	let isSweeping = $state(false);
	let prevSummaryKey = $state('');
	let summaryKey = $derived(`${summary.working}-${summary.permission}-${summary.input}-${summary.unknown}`);

	$effect(() => {
		const currentKey = summaryKey;
		const previousKey = untrack(() => prevSummaryKey);
		if (previousKey !== '' && currentKey !== previousKey) {
			isSweeping = false;
			// Force a microtask gap so Svelte re-applies the class before setting it back,
			// allowing the CSS animation to replay even for rapid back-to-back changes.
			setTimeout(() => {
				isSweeping = true;
				setTimeout(() => { isSweeping = false; }, 2000);
			}, 0);
		}
		prevSummaryKey = currentKey;
	});

	let columns = $derived(Math.max(1, Math.floor((trackWidth - 6) / 10)));
	let statusArray = $derived.by(() => {
		const total = totalSessions;
		if (total === 0) return Array(columns).fill('empty');
		// Roadmap M2: uncertain sessions get their own share, only while
		// there is one.
		const counts = summary.unknown > 0
			? [summary.working, summary.permission, summary.input, summary.unknown]
			: [summary.working, summary.permission, summary.input];
		const percentages = counts.map((c) => (c / total) * columns);
		const integerParts = percentages.map((p) => Math.floor(p));
		const remainders = percentages.map((p, i) => p - integerParts[i]);
		let allocated = integerParts.reduce((a, b) => a + b, 0);
		const result = [...integerParts];
		while (allocated < columns) {
			let maxIdx = remainders.indexOf(Math.max(...remainders));
			if (maxIdx === -1) break;
			result[maxIdx]++;
			remainders[maxIdx] = -1;
			allocated++;
		}
		const arr: string[] = [];
		for (let i = 0; i < result[0]; i++) arr.push('working');
		for (let i = 0; i < result[1]; i++) arr.push('permission');
		for (let i = 0; i < result[2]; i++) arr.push('input');
		for (let i = 0; i < (result[3] ?? 0); i++) arr.push('unknown');
		while (arr.length < columns) arr.push('empty');
		return arr;
	});

	onMount(() => {
		let unlistenFocus: (() => void) | null = null;
		let cancelled = false;

		const init = async () => {
			const demoActive = loadDemoDataIfActive();
			await initializeSessionListeners();

			if (!demoActive) {
				try {
					const initialSessions = await getSessions();
					applySessions(initialSessions);
				} catch (error) {
					console.error('Failed to fetch sessions:', error);
				}
			}

			const ul1 = await listen('tauri://focus', () => {
				// Re-sync demo mode state on every focus — user may have toggled it
				// in the main window since the last time this panel was shown.
				const demo = loadDemoDataIfActive();
				if (demo) return;

				// Demo is off — ensure isDemoMode store is cleared.
				// Don't fetch sessions independently; the poller is the single source
				// of truth and will emit sessions-updated within 3.5s.
				isDemoMode.set(false);
			});

			if (cancelled) {
				ul1();
			} else {
				unlistenFocus = ul1;
			}
		};

		init();

		return () => {
			cancelled = true;
			if (unlistenFocus) unlistenFocus();
		};
	});

	function getStatusColor(status: SessionStatus): string {
		switch (status) {
			case SessionStatus.NeedsAttention:
				return 'var(--status-permission)';
			case SessionStatus.WaitingForInput:
				return 'var(--status-input)';
			case SessionStatus.Working:
				return 'var(--status-working)';
			default:
				return 'var(--status-connecting)';
		}
	}

	/** The session whose open failed last, and why. */
	let openError = $state<{ key: string; text: string } | null>(null);

	async function handleOpen(session: Session) {
		openError = null;
		try {
			await openSession(session);
		} catch (error) {
			console.error('Failed to open:', error);
			openError = { key: sessionKeyOf(session), text: error instanceof Error ? error.message : String(error) };
		}
	}

	async function openMainWindow() {
		try {
			await invoke('show_main_window');
		} catch (error) {
			console.error('Failed to open main window:', error);
		}
	}
</script>

<div class="popover">
	<header class="popover-header">
		<span class="total-count">{totalSessions} session{totalSessions !== 1 ? 's' : ''}</span>
		<ProviderFilter compact variant="select" />
		<button class="dashboard-btn" aria-label="Open dashboard" title="Open dashboard" onclick={openMainWindow}>
			<svg aria-hidden="true" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
				<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
				<polyline points="15 3 21 3 21 9" />
				<line x1="10" y1="14" x2="21" y2="3" />
			</svg>
		</button>
	</header>

	<div class="pixel-grid" class:empty={totalSessions === 0} bind:clientWidth={trackWidth}>
		<div class="grid-inner" class:sweeping={isSweeping} style="grid-template-columns: repeat({columns}, 1fr);">
			{#each statusArray as status}
				<div class="block {status}"></div>
			{/each}
		</div>
	</div>

	<main class="popover-content">
		{#if sessions.length === 0}
			<div class="empty-state" role="status">
				{#if !$sessionsLoaded}
					<p>Scanning for sessions…</p>
				{:else}
					<p>{$providerFilter === 'all' ? 'No sessions' : `No ${providerFilterLabel($providerFilter)} sessions`}</p>
				{/if}
			</div>
		{:else}
			<div class="session-list">
				{#each sessions as session (sessionKeyOf(session))}
					{@const latest = pendingRequest(session)?.line || session.latestMessage}
					<button class="session-card" disabled={!canSessionAction(session, 'open')} onclick={() => handleOpen(session)}>
						<div class="card-top">
							<span class="session-dot" style="background: {isStatusUncertain(session) ? 'var(--text-muted)' : getStatusColor(session.status)}"></span>
							<ProviderBadge provider={session.provider} surface={session.surface} reportedSource={session.reportedSource} compact />
							<span class="session-project">{session.sessionName}</span>
							{#if canSessionAction(session, 'open')}
							<svg aria-hidden="true" class="open-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
								<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
								<polyline points="15 3 21 3 21 9" />
								<line x1="10" y1="14" x2="21" y2="3" />
							</svg>
							{/if}
						</div>
						<div class="card-title">{sessionDisplayTitle(session) || (session.provider === 'reported' ? session.id : '')}</div>
						{#if openError?.key === sessionKeyOf(session)}
							<div class="card-latest open-error" role="alert" title={openError.text}>Could not open: {openError.text}</div>
						{:else if latest}
							<div class="card-latest" title={latest}>{latest}</div>
						{/if}
					</button>
				{/each}
			</div>
		{/if}
	</main>
	<footer class="usage-footer">
		<span>USAGE</span>
		<SubscriptionUsage placement="top" />
	</footer>
</div>

<style>
	.usage-footer { display: flex; align-items: center; justify-content: space-between; flex-shrink: 0; gap: 8px; padding: 8px 10px 8px 16px; border-top: 1px solid var(--border-muted); }
	.usage-footer > span { font-size: 9px; letter-spacing: .08em; color: var(--text-muted); }

	.popover {
		display: flex;
		flex-direction: column;
		height: 100vh;
		background: var(--bg-base);
		border: 1px solid var(--border-default);
		border-radius: 10px;
		overflow: hidden;
		font-family: var(--font-mono);
		user-select: none;
		-webkit-user-select: none;
	}

	.popover-header {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto 28px;
		align-items: center;
		gap: 8px;
		padding: 10px 16px;
		flex-shrink: 0;
		border-bottom: 1px solid var(--border-muted);
	}

	.session-card:disabled { cursor: default; opacity: .82; }

	.total-count {
		font-size: 11px;
		color: var(--text-muted);
		white-space: nowrap;
	}

	.dashboard-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		position: relative;
		width: 28px;
		height: 28px;
		padding: 0;
		border: none;
		border-radius: 2px;
		background: transparent;
		color: var(--text-muted);
		cursor: pointer;
		transition: color var(--transition-fast), background var(--transition-fast);
	}

	.dashboard-btn:hover {
		color: var(--text-primary);
		background: var(--bg-elevated);
	}

	.dashboard-btn:focus-visible {
		outline: 1px solid var(--border-focus);
		outline-offset: 2px;
	}

	.dashboard-btn::before { content: ''; position: absolute; inset: -8px; }

	.pixel-grid {
		height: 16px;
		background: var(--bg-elevated);
		border-bottom: 1px solid var(--border-muted);
		padding: 3px 16px;
		flex-shrink: 0;
	}

	.pixel-grid.empty {
		opacity: 0.4;
	}

	.grid-inner {
		position: relative;
		display: grid;
		grid-template-rows: 1fr;
		gap: 2px;
		height: 100%;
	}

	.block {
		background: rgba(255, 255, 255, 0.06);
		border-radius: 1px;
		/* Every block changes color at once, with no per-block delay or glow: a
		   staggered ripple keeps WebKit restyling and repainting the grid on
		   every frame for seconds after each change. */
		transition: background-color 0.4s;
	}

	/* Brightness flash as a white overlay's opacity */
	.grid-inner::after {
		content: '';
		position: absolute;
		inset: 0;
		background: #fff;
		opacity: 0;
		pointer-events: none;
	}

	/* The sweep plays once on the whole bar, animating only transform and
	   opacity, which WebKit composites without repainting. */
	.grid-inner.sweeping {
		animation: monitor-sweep 2s ease-out forwards;
	}

	.grid-inner.sweeping::after {
		animation: monitor-flash 2s ease-out forwards;
	}

	@keyframes monitor-sweep {
		0%   { transform: scale(1); }
		20%  { transform: scale(0.99); }
		40%  { transform: scale(1.01); }
		100% { transform: scale(1); }
	}

	@keyframes monitor-flash {
		0%   { opacity: 0; }
		20%  { opacity: 0.05; }
		40%  { opacity: 0.25; }
		100% { opacity: 0; }
	}

	@media (prefers-reduced-motion: reduce) {
		.grid-inner.sweeping,
		.grid-inner.sweeping::after { animation: none; }
	}

	.block.working    { background-color: var(--status-working);    color: var(--status-working); }
	.block.permission { background-color: var(--status-permission); color: var(--status-permission); }
	.block.input      { background-color: var(--status-input);      color: var(--status-input); }
	.block.unknown    { background-color: var(--text-muted);        color: var(--text-muted); }

	.popover-content {
		flex: 1;
		overflow-y: auto;
	}

	.empty-state {
		display: flex;
		align-items: center;
		justify-content: center;
		height: 100%;
		color: var(--text-muted);
		font-size: 11px;
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.empty-state p {
		margin: 0;
	}

	.session-list {
		display: flex;
		flex-direction: column;
	}

	.session-card {
		display: flex;
		flex-direction: column;
		gap: 3px;
		padding: 9px 16px;
		border: none;
		border-bottom: 1px solid var(--border-muted);
		background: transparent;
		color: var(--text-primary);
		font-family: var(--font-mono);
		cursor: pointer;
		transition: background var(--transition-fast);
		text-align: left;
		width: 100%;
	}

	.session-card:last-child {
		border-bottom: none;
	}

	.session-card:hover {
		background: var(--bg-elevated);
	}

	.session-card:focus-visible {
		outline: none;
	}

	.card-top {
		display: flex;
		align-items: center;
		gap: 8px;
	}

	.session-dot {
		width: 6px;
		height: 6px;
		border-radius: 0;
		flex-shrink: 0;
	}

	.session-project {
		flex: 1;
		font-size: 12px;
		font-weight: 600;
		color: var(--text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.open-icon {
		flex-shrink: 0;
		opacity: 0;
		color: var(--text-muted);
		transition: opacity var(--transition-fast);
	}

	.session-card:hover .open-icon {
		opacity: 1;
	}

	.card-title {
		font-size: 11px;
		color: var(--text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		padding-left: 14px;
	}

	.card-latest {
		font-size: 10px;
		color: var(--text-muted);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		padding-left: 14px;
	}

	.open-error {
		color: var(--accent-red);
	}
</style>
