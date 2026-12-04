<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { clearLocalIndex, getLocalIndexStatus, previewLocalIndexRetention, setLocalIndexRetention } from '$lib/api';
	import {
		RETENTION_OPTIONS,
		UNREADABLE_TEXT,
		clearConfirmText,
		confirmed,
		keptLabel,
		nextConfirmStep,
		retentionConfirmText,
		retentionLabel,
		retentionNeedsConfirm,
		retentionReask,
		NOTHING_REMOVED,
		retentionOption,
		type ConfirmEvent,
		type ConfirmStep,
		type ConfirmText,
		type LocalIndexStatus,
		type RetentionPreview
	} from '$lib/local-index-utils';

	let status = $state<LocalIndexStatus | null>(null);
	let error = $state<string | null>(null);

	// Two actions remove sessions, and both ask once more: Clear index, and
	// a retention that removes sessions now.
	let clearStep = $state<ConfirmStep>('idle');
	let retentionStep = $state<ConfirmStep>('idle');
	/** A retention change (its preview included) is running. */
	let saving = $state(false);
	let pendingDays = $state<number | null>(null);
	/** The counts the open question shows: sent as what the user confirmed. */
	let pendingRemoves = $state<RetentionPreview>(NOTHING_REMOVED);
	let retentionQuestion = $state<ConfirmText | null>(null);

	let root = $state<HTMLElement>();
	let clearButton = $state<HTMLButtonElement>();
	let clearCancel = $state<HTMLButtonElement>();
	let retentionCancel = $state<HTMLButtonElement>();
	let optionButtons = $state<HTMLButtonElement[]>([]);
	/** The option button the retention question came from. */
	let retentionOrigin = -1;

	let readOnly = $derived(!!status?.stats?.readOnly);
	let current = $derived(status ? retentionOption(status.retentionDays) : null);
	let busy = $derived(saving || clearStep === 'running');
	let sessions = $derived(status?.stats?.sessions ?? 0);
	let clearQuestion = $derived(clearConfirmText(status?.stats));

	onMount(() => {
		getLocalIndexStatus()
			.then((value) => (status = value))
			.catch((e) => (error = String(e)));
	});

	// A hidden section (another Settings section, another tab) drops an open
	// question: an element under `display: none` has no client rects.
	$effect(() => {
		const element = root;
		if (!element) return;
		const observer = new IntersectionObserver(() => {
			if (element.getClientRects().length > 0) return;
			if (clearStep === 'confirm') clearStep = 'idle';
			if (retentionStep === 'confirm') retentionStep = 'idle';
		});
		observer.observe(element);
		return () => observer.disconnect();
	});

	async function focusLater(target: () => HTMLElement | undefined) {
		await tick();
		target()?.focus();
	}

	/** Set the retention; the new preview to ask about when the sessions
	 * that would go now are not the ones in `expected`, else `null`. */
	async function save(days: number | null, expected: RetentionPreview, confirm: boolean): Promise<RetentionPreview | null> {
		error = null;
		try {
			const change = await setLocalIndexRetention(days, expected, confirm);
			status = change.status;
			return retentionReask(change);
		} catch (e) {
			error = String(e);
			return null;
		}
	}

	/** Show (or show again, with new counts) the retention question. */
	function askRetention(days: number | null, removes: RetentionPreview, event: ConfirmEvent) {
		pendingDays = days;
		pendingRemoves = removes;
		retentionQuestion = retentionConfirmText(days, removes);
		retentionStep = nextConfirmStep(retentionStep, event);
		focusLater(() => retentionCancel);
	}

	async function chooseRetention(days: number | null, index: number) {
		if (busy || readOnly || retentionStep !== 'idle' || (status && status.retentionDays === days)) return;
		saving = true;
		error = null;
		try {
			const preview = await previewLocalIndexRetention(days);
			retentionOrigin = index;
			if (retentionNeedsConfirm(preview)) {
				askRetention(days, preview, 'request');
			} else {
				const reask = await save(days, preview, false);
				if (reask) askRetention(days, reask, 'request');
			}
		} catch (e) {
			error = String(e);
		} finally {
			saving = false;
		}
	}

	function retentionEvent(event: ConfirmEvent) {
		retentionStep = nextConfirmStep(retentionStep, event);
		if (retentionStep === 'idle') focusLater(() => optionButtons[retentionOrigin]);
	}

	async function confirmRetention() {
		if (!confirmed(retentionStep)) return;
		retentionStep = nextConfirmStep(retentionStep, 'confirm');
		saving = true;
		const reask = await save(pendingDays, pendingRemoves, true);
		saving = false;
		if (reask) askRetention(pendingDays, reask, 'changed');
		else retentionEvent('done');
	}

	function clearEvent(event: ConfirmEvent) {
		clearStep = nextConfirmStep(clearStep, event);
		if (clearStep === 'confirm') focusLater(() => clearCancel);
		else if (clearStep === 'idle') focusLater(() => clearButton);
	}

	async function confirmClear() {
		if (!confirmed(clearStep)) return;
		clearStep = nextConfirmStep(clearStep, 'confirm');
		error = null;
		try {
			status = await clearLocalIndex(true);
		} catch (e) {
			error = String(e);
		} finally {
			clearEvent('done');
		}
	}

	function escapeCancels(cancel: () => void) {
		return (event: KeyboardEvent) => {
			if (event.key === 'Escape') {
				event.stopPropagation();
				cancel();
			}
		};
	}
</script>

{#if status || error}
	<section class="section-block index-block" aria-labelledby="history-index-title" bind:this={root}>
		<div class="section-heading">
			<h3 id="history-index-title">History index</h3>
			<span>Kept on this computer</span>
		</div>
		<p class="intro">Keeps sessions in History and Cost after their transcripts are deleted: the session list, cost per day and an activity summary. Conversation text is never kept.</p>
		{#if status?.unreadable}
			<div class="setting-row"><span>{UNREADABLE_TEXT}<small class="path">{status.path}</small></span></div>
		{:else if status}
			<div class="setting-row"><span>File<small class="path">{status.path}</small></span></div>
			<div class="setting-row"><span>Kept</span><span class="value">{keptLabel(status)}</span></div>
			<div class="setting-row">
				{#if retentionStep === 'idle'}
					<div id="history-index-retention">Keep sessions for<small>{#if saving}Saving…{:else}Older sessions are removed from the index.{#if !current} Now: {retentionLabel(status.retentionDays)}.{/if}{/if}</small></div>
					<div class="options" role="group" aria-labelledby="history-index-retention" aria-busy={saving}>
						{#each RETENTION_OPTIONS as option, i}
							<button bind:this={optionButtons[i]} class:active={current?.days === option.days} aria-pressed={current?.days === option.days} disabled={busy || readOnly} onclick={() => chooseRetention(option.days, i)}>{option.label}</button>
						{/each}
					</div>
				{:else}
					<!-- svelte-ignore a11y_no_static_element_interactions -->
					<div class="confirm-row" onkeydown={escapeCancels(() => retentionEvent('cancel'))}>
						<span>{retentionQuestion?.question}{#if retentionQuestion?.warning}<small>{retentionQuestion.warning}</small>{/if}{#if retentionStep === 'running'}<small>Saving…</small>{/if}</span>
						<span class="confirm">
							<button class="danger" disabled={retentionStep === 'running'} onclick={confirmRetention}>Remove</button>
							<button bind:this={retentionCancel} disabled={retentionStep === 'running'} onclick={() => retentionEvent('cancel')}>Cancel</button>
						</span>
					</div>
				{/if}
			</div>
			<div class="setting-row">
				{#if clearStep === 'idle'}
					<span>Clear index<small>Removes everything the index kept. Sessions whose transcripts are still on disk are added back at the next update.</small></span>
					<button bind:this={clearButton} disabled={busy || readOnly || sessions === 0} onclick={() => clearEvent('request')}>Clear index</button>
				{:else}
					<!-- svelte-ignore a11y_no_static_element_interactions -->
					<div class="confirm-row" onkeydown={escapeCancels(() => clearEvent('cancel'))}>
						<span>{clearQuestion.question}{#if clearQuestion.warning}<small>{clearQuestion.warning}</small>{/if}</span>
						<span class="confirm">
							<button class="danger" disabled={clearStep === 'running'} onclick={confirmClear}>{clearStep === 'running' ? 'Clearing…' : 'Clear'}</button>
							<button bind:this={clearCancel} disabled={clearStep === 'running'} onclick={() => clearEvent('cancel')}>Cancel</button>
						</span>
					</div>
				{/if}
			</div>
			{#if readOnly}<p class="note">This index was written by a newer c9watch and is read-only here.</p>{/if}
		{/if}
		{#if error && !(status?.unreadable)}<p class="error" role="alert">{error}</p>{/if}
	</section>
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
	.confirm-row { display: flex; flex: 1; align-items: center; justify-content: space-between; gap: var(--space-xl); }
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
	@media (max-width: 640px) { .setting-row, .confirm-row { align-items: flex-start; flex-wrap: wrap; gap: var(--space-md); } .options { flex-wrap: wrap; } }
	@media (prefers-reduced-motion: reduce) { button { transition: none; } }
</style>
