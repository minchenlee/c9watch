<script lang="ts">
	import { onMount } from 'svelte';
	import { PROVIDERS } from '$lib/provider';

	/**
	 * Shown on the Monitor until the first session list arrives, so an
	 * unfinished first scan is not mistaken for "no sessions". The backend
	 * scans every provider in one pass and reports no steps, so the bar is
	 * indeterminate and the elapsed time is the honest progress.
	 */
	interface Props {
		/** Providers being scanned; all registered ones by default. */
		providers?: ReadonlyArray<{ id: string; filterLabel: string }>;
	}

	let { providers = PROVIDERS }: Props = $props();

	const SLOW_AFTER_S = 8;
	let elapsed = $state(0);

	onMount(() => {
		const started = Date.now();
		const timer = setInterval(() => {
			elapsed = Math.floor((Date.now() - started) / 1000);
		}, 1000);
		return () => clearInterval(timer);
	});
</script>

<div class="scanning-state" role="status" aria-live="polite" aria-busy="true">
	<div class="scan-visual" aria-hidden="true">
		<div class="scan-line"></div>
		<div class="scan-core"></div>
	</div>
	<div class="scan-content">
		<h2>Scanning for sessions</h2>
		<ul class="scan-providers" aria-label="Providers being scanned">
			{#each providers as provider (provider.id)}
				<li>{provider.filterLabel}</li>
			{/each}
		</ul>
		<div class="scan-bar" aria-hidden="true"><div class="scan-bar-fill"></div></div>
		<p class="scan-elapsed">
			{#if elapsed >= SLOW_AFTER_S}
				Still scanning · {elapsed}s · the first scan reads every session log and can take a while
			{:else}
				Reading processes and session logs{elapsed > 0 ? ` · ${elapsed}s` : ''}
			{/if}
		</p>
	</div>
</div>

<style>
	.scanning-state {
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		height: 100%;
		text-align: center;
		gap: var(--space-3xl);
		max-width: 1200px;
		margin: 0 auto;
		padding: var(--space-3xl) var(--space-lg);
	}

	.scan-visual {
		position: relative;
		width: 80px;
		height: 80px;
		border: 1px solid var(--border-default);
		display: flex;
		align-items: center;
		justify-content: center;
		overflow: hidden;
	}

	.scan-core {
		width: 8px;
		height: 8px;
		background: var(--text-secondary);
	}

	.scan-line {
		position: absolute;
		left: 0;
		right: 0;
		height: 1px;
		background: var(--text-secondary);
		opacity: 0.7;
		animation: scan-sweep 1.6s ease-in-out infinite alternate;
	}

	.scan-content {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: var(--space-md);
		width: min(420px, 100%);
	}

	.scan-content h2 {
		font-family: var(--font-pixel-grid);
		font-size: 18px;
		font-weight: 500;
		color: var(--text-primary);
		text-transform: uppercase;
		letter-spacing: 0.15em;
		margin: 0;
	}

	.scan-providers {
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: var(--space-xs);
		margin: 0;
		padding: 0;
		list-style: none;
	}

	.scan-providers li {
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.08em;
		padding: 2px 6px;
		border: 1px solid var(--border-default);
		white-space: nowrap;
	}

	.scan-bar {
		position: relative;
		width: 100%;
		height: 2px;
		margin-top: var(--space-sm);
		background: var(--border-default);
		overflow: hidden;
	}

	.scan-bar-fill {
		position: absolute;
		top: 0;
		bottom: 0;
		width: 30%;
		background: var(--text-secondary);
		animation: scan-bar 1.4s ease-in-out infinite;
	}

	.scan-elapsed {
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
		margin: 0;
		font-variant-numeric: tabular-nums;
	}

	@keyframes scan-sweep {
		from { top: 8%; }
		to { top: 92%; }
	}

	@keyframes scan-bar {
		from { left: -30%; }
		to { left: 100%; }
	}

	@media (prefers-reduced-motion: reduce) {
		.scan-line,
		.scan-bar-fill {
			animation: none;
		}
		.scan-bar-fill {
			left: 0;
			width: 100%;
			opacity: 0.4;
		}
	}
</style>
