<script lang="ts">
	import type { SessionProvider } from '$lib/types';
	import { BATCH_SIZE } from '$lib/slidingWindow.svelte';
	import { sessionCostMap, costMode } from '$lib/stores/cost';
	import { providerSessionKey } from '$lib/provider';
	import { formatCost, formatTokens, formatCostOrTokens, modelDisplayName } from '$lib/cost-utils';
	import { isCostAvailable } from '$lib/cost-semantics';
	import { conversationLoad, conversationLoadLabel, isSessionLoading } from '$lib/stores/conversation-loader';

	interface Props {
		sessionId: string;
		provider?: SessionProvider;
		total: number;
		start: number;
		end: number;
	}

	let { sessionId, provider, total, start, end }: Props = $props();
	let cost = $derived($sessionCostMap.get(providerSessionKey(provider, sessionId)));
	let loadLabel = $derived(isSessionLoading(sessionId, provider, $conversationLoad) ? conversationLoadLabel($conversationLoad) : null);
</script>

<span class="message-count">{#if total > BATCH_SIZE}{start + 1}–{end} / {/if}{total} messages</span>
{#if loadLabel}
	<span class="separator">·</span>
	<span class="load-label">{loadLabel}</span>
{/if}
{#if cost}
	{@const priced = isCostAvailable(cost)}
	{@const tokens = formatTokens(cost.totalTokens)}
	{@const model = modelDisplayName(cost.model)}
	<span class="separator">·</span>
	<span class="cost-breakdown" title="{priced ? `Total cost: ${formatCost(cost.cost)}` : 'USD pricing unavailable'} · {tokens} tokens · {model}">
		<span class="cost-primary">{formatCostOrTokens(cost.cost, cost.totalTokens, $costMode, priced)}</span>
		<span class="cost-secondary">· {$costMode === 'usd' ? tokens + ' tok' : formatCostOrTokens(cost.cost, cost.totalTokens, 'usd', priced)}</span>
		<span class="cost-secondary">· {model}</span>
	</span>
{/if}

<style>
	.message-count {
		color: var(--text-muted);
	}

	.load-label {
		font-family: var(--font-pixel);
		font-size: 11px;
		letter-spacing: 0.08em;
		color: var(--status-working);
	}

	.separator {
		color: var(--text-muted);
	}

	.cost-breakdown {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		letter-spacing: 0.05em;
		text-transform: var(--cost-text-transform, inherit);
	}
</style>
