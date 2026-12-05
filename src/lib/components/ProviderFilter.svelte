<script lang="ts">
	import { providerFilter } from '$lib/stores/provider-filter';
	import { ALL_PROVIDERS_LABEL, PROVIDERS, type ProviderFilter as ProviderFilterValue } from '$lib/provider';
	import Select from '$lib/components/ui/Select.svelte';

	interface Props {
		compact?: boolean;
		variant?: 'segmented' | 'select';
	}
	let { compact = false, variant = 'segmented' }: Props = $props();
	const options: Array<{ value: ProviderFilterValue; label: string; short: string }> = [
		{ value: 'all', label: ALL_PROVIDERS_LABEL, short: 'ALL' },
		...PROVIDERS.map((p) => ({ value: p.id, label: p.filterLabel, short: p.label }))
	];
	/** Menu marker colour per provider; others get an empty outline. */
	const MARKERS: Partial<Record<ProviderFilterValue, string>> = {
		claudeCode: 'var(--accent-amber)',
		codex: 'var(--accent-blue)',
		cursor: 'var(--accent-purple)',
		pi: 'var(--accent-green)',
		opencode: 'var(--accent-pink)'
	};
	const selectOptions = options.map((option) => ({
		value: option.value,
		label: option.short,
		marker: MARKERS[option.value] ?? null
	}));
</script>

{#if variant === 'select'}
	<div class="provider-select" class:compact>
		<span class="select-label" aria-hidden="true">SHOW</span>
		<Select
			options={selectOptions}
			value={$providerFilter}
			ariaLabel="Filter sessions by provider"
			onchange={(next) => providerFilter.set(next)}
			--select-height={compact ? '22px' : '26px'}
			--select-font-size={compact ? '10px' : '11px'}
			--select-option-height={compact ? '24px' : '28px'}
		/>
	</div>
{:else}
	<div class="provider-filter" class:compact role="group" aria-label="Filter sessions by provider">
		{#each options as option}
			<button type="button" class:active={$providerFilter === option.value} aria-pressed={$providerFilter === option.value} title={option.label} onclick={() => providerFilter.set(option.value)}>
				{compact ? option.short : option.label}
			</button>
		{/each}
	</div>
{/if}

<style>
	.provider-filter { display: inline-flex; padding: 2px; gap: 2px; border: 1px solid var(--border-muted); border-radius: 4px; background: var(--bg-base); }
	.provider-filter button { border: 0; border-radius: 2px; padding: 5px 8px; background: transparent; color: var(--text-muted); font: 700 9px/1 var(--font-mono); letter-spacing: .04em; cursor: pointer; transition: color var(--transition-fast), background var(--transition-fast); }
	.provider-filter button:hover { color: var(--text-primary); }
	.provider-filter button.active { color: var(--text-primary); background: var(--bg-elevated); box-shadow: inset 0 0 0 1px var(--border-default); }
	.compact button { padding: 4px 6px; font-size: 8px; }
	.provider-select { display: inline-flex; align-items: center; gap: var(--space-sm); color: var(--text-muted); }
	.select-label { font: 700 10px/1 var(--font-mono); letter-spacing: .08em; }
	.provider-select :global(.c9-select .trigger) { min-width: 112px; }
	.provider-select.compact :global(.c9-select .trigger) { min-width: 96px; }
	@media (max-width: 720px) { .provider-filter:not(.compact) button { padding-inline: 6px; font-size: 8px; } }
</style>
