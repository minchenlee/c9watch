<script lang="ts">
	import { onMount } from 'svelte';
	import type { HistoryEntry, SessionActivity } from '$lib/types';
	import { getGoneSessionActivity } from '$lib/api';
	import { supportsActivity } from '$lib/activity-utils';
	import { SOURCE_GONE_BADGE, goneSummary } from '$lib/local-index-utils';
	import ConversationOverlay from './ConversationOverlay.svelte';
	import ProviderBadge from './ProviderBadge.svelte';

	/**
	 * A History session whose transcript the harness deleted. There is no
	 * conversation to load: this shows what the local index kept.
	 */
	interface Props {
		entry: HistoryEntry;
		/** The History list's time text, so both say the same. */
		formatTime: (ms: number) => string;
		onclose: () => void;
	}

	let { entry, formatTime, onclose }: Props = $props();

	let activity = $state<SessionActivity | null>(null);
	/**
	 * `loaded`: the summary, or nothing was kept for this session.
	 * `failed`: the index or the kept summary could not be read, or the
	 * request failed; not the same as nothing kept.
	 */
	let load = $state<'loading' | 'loaded' | 'failed'>('loading');
	let summary = $derived(goneSummary(entry, activity, formatTime));
	let title = $derived(entry.customTitle || entry.codexTitle || entry.cursorTitle || entry.aiTitle || entry.projectName);

	onMount(() => {
		let current = true;
		const provider = entry.provider ?? 'claudeCode';
		if (supportsActivity(provider)) {
			getGoneSessionActivity(entry.sessionId, provider)
				.then((value) => {
					if (!current) return;
					if (value.state === 'unreadable') {
						console.error('[history] activity summary of a removed transcript:', value.reason);
						load = 'failed';
						return;
					}
					activity = value.state === 'found' ? value.activity : null;
					load = 'loaded';
				})
				.catch((error) => {
					if (!current) return;
					console.error('[history] activity summary of a removed transcript:', error);
					load = 'failed';
				});
		} else {
			load = 'loaded';
		}
		return () => { current = false; };
	});
</script>

<ConversationOverlay {onclose}>
	<header class="overlay-header" data-tauri-drag-region>
		<div class="header-title" data-tauri-drag-region>
			<ProviderBadge provider={entry.provider} surface={entry.surface} />
			<h2 id="overlay-title" class="project-name">{title}</h2>
		</div>
		<span class="gone-label">{SOURCE_GONE_BADGE}</span>
		<button type="button" class="close-btn" onclick={onclose} aria-label="Close">×</button>
	</header>

	<div class="gone-area">
		<p class="gone-note">The transcript of this session was removed. c9watch kept this summary; it never keeps the conversation itself.</p>
		<dl class="gone-rows">
			{#each summary.rows as row (row.label)}
				<dt>{row.label}</dt><dd>{row.value}</dd>
			{/each}
		</dl>
		{#if load === 'failed'}
			<p class="gone-note">The activity summary could not be read.</p>
		{:else if load === 'loaded' && !summary.hasActivity}
			<p class="gone-note">No activity summary was kept for this session.</p>
		{/if}
		{#if summary.files.length > 0}
			<div class="gone-files">
				<span class="gone-files-title">Files changed</span>
				<ul>
					{#each summary.files as file, i (i)}<li>{file}</li>{/each}
				</ul>
				{#if summary.moreFiles > 0}<span class="gone-more">and {summary.moreFiles} more</span>{/if}
			</div>
		{/if}
	</div>

	{#snippet sidebar()}{/snippet}
	{#snippet mobileNav()}{/snippet}
</ConversationOverlay>

<style>
	.overlay-header {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		padding: var(--space-lg) var(--space-xl);
		border-bottom: 1px solid var(--border-default);
	}

	.header-title {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		min-width: 0;
		flex: 1;
	}

	.project-name {
		font-family: var(--font-sans);
		font-size: 16px;
		font-weight: 600;
		color: var(--text-primary);
		margin: 0;
		letter-spacing: 0.05em;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.gone-label {
		font-family: var(--font-pixel);
		font-size: 9px;
		color: var(--text-muted);
		padding: 1px 5px;
		border: 1px solid var(--border-muted);
		letter-spacing: 0.08em;
		line-height: 1;
		text-transform: uppercase;
		white-space: nowrap;
		flex-shrink: 0;
	}

	.close-btn {
		flex-shrink: 0;
		width: 28px;
		height: 28px;
		background: transparent;
		border: 1px solid var(--border-default);
		color: var(--text-secondary);
		font-size: 16px;
		line-height: 1;
		cursor: pointer;
	}

	.close-btn:hover {
		color: var(--text-primary);
		border-color: var(--text-secondary);
	}

	.close-btn:focus-visible {
		outline: 1px solid var(--border-focus);
		outline-offset: 0;
	}

	.gone-area {
		flex: 1;
		overflow-y: auto;
		padding: var(--space-xl);
		display: flex;
		flex-direction: column;
		gap: var(--space-lg);
		font-family: var(--font-mono);
		font-size: 13px;
		color: var(--text-secondary);
	}

	.gone-note {
		margin: 0;
		font-family: var(--font-sans);
		color: var(--text-muted);
		line-height: 1.55;
		max-width: 72ch;
	}

	.gone-rows {
		display: grid;
		grid-template-columns: max-content minmax(0, 1fr);
		gap: var(--space-sm) var(--space-lg);
		margin: 0;
	}

	.gone-rows dt {
		color: var(--text-muted);
	}

	.gone-rows dd {
		margin: 0;
		color: var(--text-primary);
		overflow-wrap: anywhere;
	}

	.gone-files {
		display: flex;
		flex-direction: column;
		gap: var(--space-xs);
	}

	.gone-files-title {
		color: var(--text-muted);
	}

	.gone-files ul {
		margin: 0;
		padding-left: var(--space-lg);
		color: var(--text-primary);
	}

	.gone-more {
		color: var(--text-muted);
	}

	@media (max-width: 768px) {
		.overlay-header {
			padding: var(--space-md);
		}

		.gone-area {
			padding: var(--space-md);
		}
	}
</style>
