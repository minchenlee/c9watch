<script lang="ts">
	import type { Session } from '$lib/types';
	import { getSessionStatusLabel } from '$lib/status-utils';
	import { formatTimeSince } from '$lib/time-utils';
	import ConversationOverlay from './ConversationOverlay.svelte';
	import ProviderBadge from './ProviderBadge.svelte';

	/**
	 * A session of a source without an adapter, known only from
	 * `c9watch report`. There is no conversation to load: this shows the
	 * status c9watch keeps (the pattern of HistoryGoneOverlay).
	 */
	interface Props {
		session: Session;
		onclose: () => void;
	}

	let { session, onclose }: Props = $props();

	let rows = $derived.by(() => {
		const out: { label: string; value: string }[] = [];
		if (session.projectPath) out.push({ label: 'Project', value: session.projectPath });
		out.push({ label: 'Status', value: getSessionStatusLabel(session.status, session.pendingToolName) });
		if (session.pendingToolName) out.push({ label: 'Tool', value: session.pendingToolName });
		if (session.modified) out.push({ label: 'Last active', value: formatTimeSince(session.modified) });
		out.push({ label: 'Session', value: session.id });
		return out;
	});
</script>

<ConversationOverlay {onclose}>
	<header class="overlay-header" data-tauri-drag-region>
		<div class="header-title" data-tauri-drag-region>
			<ProviderBadge provider={session.provider} surface={session.surface} reportedSource={session.reportedSource} />
			<h2 id="overlay-title" class="project-name">{session.sessionName}</h2>
		</div>
		<button type="button" class="close-btn" onclick={onclose} aria-label="Close">×</button>
	</header>

	<div class="reported-area">
		<p class="reported-note">This session is reported by a hook (c9watch report). c9watch keeps only its status, never the conversation.</p>
		<dl class="reported-rows">
			{#each rows as row (row.label)}
				<dt>{row.label}</dt><dd>{row.value}</dd>
			{/each}
		</dl>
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

	.reported-area {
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

	.reported-note {
		margin: 0;
		font-family: var(--font-sans);
		color: var(--text-muted);
		line-height: 1.55;
		max-width: 72ch;
	}

	.reported-rows {
		display: grid;
		grid-template-columns: max-content minmax(0, 1fr);
		gap: var(--space-sm) var(--space-lg);
		margin: 0;
	}

	.reported-rows dt {
		color: var(--text-muted);
	}

	.reported-rows dd {
		margin: 0;
		color: var(--text-primary);
		overflow-wrap: anywhere;
	}

	@media (max-width: 768px) {
		.overlay-header {
			padding: var(--space-md);
		}

		.reported-area {
			padding: var(--space-md);
		}
	}
</style>
