<script lang="ts">
	import { harnessNotice } from '$lib/harness-utils';
	import type { HarnessDoctorReport, UnreadableSource } from '$lib/types';

	interface Props {
		report: HarnessDoctorReport | null;
		unreadable: UnreadableSource[];
	}

	let { report, unreadable }: Props = $props();
	let notice = $derived(harnessNotice(report, unreadable));
</script>

{#if notice}
	<div class="harness-notice" role="status">
		<svg class="notice-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
			<circle cx="12" cy="12" r="10" />
			<line x1="12" y1="8" x2="12" y2="12" />
			<line x1="12" y1="16" x2="12.01" y2="16" />
		</svg>
		<span class="notice-text">{notice}</span>
	</div>
{/if}

<style>
	.harness-notice {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		margin-top: var(--space-md);
		padding: var(--space-xs) var(--space-md);
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-secondary);
	}

	.notice-icon {
		flex-shrink: 0;
		color: var(--accent-amber);
	}

	.notice-text {
		line-height: 1.4;
	}
</style>
