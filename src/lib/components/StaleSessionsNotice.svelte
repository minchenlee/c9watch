<script lang="ts">
	import { staleSessionsNotice } from '$lib/session-utils';
	import type { SessionProvider } from '$lib/types';

	interface Props {
		stale: boolean;
		staleProviders: SessionProvider[];
	}

	let { stale, staleProviders }: Props = $props();
	let notice = $derived(staleSessionsNotice({ sessionsStale: stale, staleProviders }));
</script>

{#if notice}
	<div class="stale-notice" role="status">
		<svg class="notice-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
			<path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z" />
			<line x1="12" y1="9" x2="12" y2="13" />
			<line x1="12" y1="17" x2="12.01" y2="17" />
		</svg>
		<span class="notice-text">{notice}</span>
	</div>
{/if}

<style>
	.stale-notice {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		margin-top: var(--space-md);
		padding: var(--space-sm) var(--space-md);
		border: 1px solid var(--accent-amber);
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-primary);
	}

	.notice-icon {
		flex-shrink: 0;
		color: var(--accent-amber);
	}

	.notice-text {
		line-height: 1.4;
	}
</style>
