<script lang="ts">
	import { onMount } from 'svelte';
	import { clearLocalIndex, getLocalIndexStatus, setLocalIndexRetention } from '$lib/api';
	import {
		RETENTION_OPTIONS,
		clearConfirmed,
		keptLabel,
		nextClearStep,
		retentionLabel,
		retentionOption,
		type ClearEvent,
		type ClearStep,
		type LocalIndexStatus
	} from '$lib/local-index-utils';

	let status = $state<LocalIndexStatus | null>(null);
	let error = $state<string | null>(null);
	let saving = $state(false);
	let clearStep = $state<ClearStep>('idle');

	let readOnly = $derived(!!status?.stats?.readOnly);
	let current = $derived(status ? retentionOption(status.retentionDays) : null);
	let busy = $derived(saving || clearStep === 'clearing');

	const step = (event: ClearEvent) => (clearStep = nextClearStep(clearStep, event));

	onMount(async () => {
		try {
			status = await getLocalIndexStatus();
		} catch (e) {
			error = String(e);
		}
	});

	async function chooseRetention(days: number | null) {
		if (busy || readOnly || (status && status.retentionDays === days)) return;
		saving = true;
		error = null;
		try {
			status = await setLocalIndexRetention(days);
		} catch (e) {
			error = String(e);
		} finally {
			saving = false;
		}
	}

	async function confirmClear() {
		if (!clearConfirmed(clearStep)) return;
		step('confirm');
		error = null;
		try {
			status = await clearLocalIndex(true);
		} catch (e) {
			error = String(e);
		} finally {
			step('done');
		}
	}
</script>

{#if status || error}
	<div class="section-block index-block" aria-labelledby="history-index-title">
		<div class="section-heading">
			<h3 id="history-index-title">History index</h3>
			<span>Kept on this computer</span>
		</div>
		<p class="intro">Keeps sessions in History and Cost after their transcripts are deleted: the session list, cost per day and an activity summary. Conversation text is never kept.</p>
		{#if status}
			<div class="setting-row"><span>File<small class="path">{status.path}</small></span></div>
			<div class="setting-row"><span>Kept</span><span class="value">{keptLabel(status)}</span></div>
			<div class="setting-row"><div id="history-index-retention">Keep sessions for<small>Older sessions are removed from the index.{#if !current} Now: {retentionLabel(status.retentionDays)}.{/if}</small></div>
				<div class="options" role="group" aria-labelledby="history-index-retention">
					{#each RETENTION_OPTIONS as option}
						<button class:active={current?.days === option.days} aria-pressed={current?.days === option.days} disabled={busy || readOnly} onclick={() => chooseRetention(option.days)}>{option.label}</button>
					{/each}
				</div>
			</div>
			<div class="setting-row">
				{#if clearStep === 'idle'}
					<span>Clear index<small>Removes everything the index kept. Transcripts on disk are not touched.</small></span>
					<button disabled={busy || readOnly || !status.exists} onclick={() => step('request')}>Clear index</button>
				{:else}
					<span>Remove all {status.stats?.sessions ?? 0} sessions from the index?<small>This cannot be undone.</small></span>
					<span class="confirm">
						<button class="danger" disabled={clearStep === 'clearing'} onclick={confirmClear}>{clearStep === 'clearing' ? 'Clearing…' : 'Clear'}</button>
						<button disabled={clearStep === 'clearing'} onclick={() => step('cancel')}>Cancel</button>
					</span>
				{/if}
			</div>
			{#if readOnly}<p class="note">This index was written by a newer c9watch and is read-only here.</p>{/if}
		{/if}
		{#if error}<p class="error" role="alert">{error}</p>{/if}
	</div>
{/if}

<style>
	.section-block { border-top: 1px solid var(--border-default); padding-top: var(--space-xl); margin-top: var(--space-2xl); color: var(--text-primary); font: 14px/1.5 var(--font-sans); }
	.section-heading { display: flex; align-items: baseline; justify-content: space-between; gap: var(--space-lg); margin-bottom: var(--space-lg); }
	h3 { margin: 0; font: 600 13px/1.5 var(--font-pixel); text-transform: uppercase; letter-spacing: .1em; }
	.section-heading span { color: var(--text-secondary); font-size: 13px; line-height: 1.55; }
	p { margin: 0; }
	.intro, small, .note { color: var(--text-description); font-size: 13px; line-height: 1.55; }
	.intro { max-width: 72ch; }
	.setting-row { display: flex; align-items: center; justify-content: space-between; gap: var(--space-xl); padding: var(--space-lg) 0; border-bottom: 1px solid var(--border-default); }
	small { display: block; max-width: 42ch; margin-top: var(--space-xs); }
	small.path { max-width: none; font: 12px/1.5 var(--font-mono); overflow-wrap: anywhere; }
	.value { font: 12px/1.5 var(--font-mono); color: var(--text-secondary); }
	button { flex-shrink: 0; min-width: 42px; padding: 4px var(--space-sm); border: 1px solid var(--border-default); border-radius: 0; background: transparent; color: var(--text-description); font: 11px/1.5 var(--font-pixel); text-transform: uppercase; letter-spacing: .05em; cursor: pointer; transition: color var(--transition-fast), background var(--transition-fast); }
	button:hover:not(:disabled) { background: rgba(255,255,255,.08); color: var(--text-primary); }
	button.active { background: rgba(255,255,255,.1); color: var(--text-primary); }
	button:disabled { opacity: .5; cursor: not-allowed; }
	button.danger { color: var(--accent-red); border-color: color-mix(in srgb, var(--accent-red) 40%, transparent); }
	button:focus-visible { outline: 1px solid var(--border-focus); outline-offset: 0; }
	.options { display: inline-flex; flex-shrink: 0; border: 1px solid var(--border-default); }
	.options button { border: 0; }
	.confirm { display: inline-flex; gap: var(--space-sm); flex-shrink: 0; }
	.note { padding-top: var(--space-lg); }
	.error { margin-top: var(--space-md); color: var(--accent-red); font-size: 14px; overflow-wrap: anywhere; }
	@media (max-width: 720px) { .section-heading { align-items: flex-start; flex-direction: column; gap: var(--space-sm); } }
	@media (max-width: 640px) { .setting-row { align-items: flex-start; flex-wrap: wrap; gap: var(--space-md); } .options { flex-wrap: wrap; } }
	@media (prefers-reduced-motion: reduce) { button { transition: none; } }
</style>
