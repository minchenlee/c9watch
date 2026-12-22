<script lang="ts">
	/** An empty list because of a search or a filter, with the way out of it. */
	interface Props {
		text: string;
		hint?: string;
		onclear: () => void;
		clearLabel?: string;
	}

	let { text, hint, onclear, clearLabel = 'Clear search' }: Props = $props();
</script>

<div class="no-matches" role="status">
	<p>{text}</p>
	{#if hint}<p class="hint">{hint}</p>{/if}
	<button type="button" onclick={onclear}>{clearLabel}</button>
</div>

<style>
	.no-matches { display: flex; flex-direction: column; align-items: center; gap: var(--space-sm); padding: 72px var(--space-lg); text-align: center; }
	p { font-size: 15px; color: var(--text-primary); overflow-wrap: anywhere; }
	.hint { font-size: 13px; color: var(--text-secondary); }
	button { margin-top: var(--space-sm); padding: 7px 14px; border: 1px solid var(--border-default); border-radius: var(--radius-md); font-size: 13px; color: var(--text-primary); }
	button:hover { border-color: var(--text-muted); }
</style>
