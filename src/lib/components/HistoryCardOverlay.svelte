<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { scale } from '$lib/transitions';
	import { quintOut } from 'svelte/easing';
	import type { HistoryEntry, Conversation } from '$lib/types';
	import MessageBubble from './MessageBubble.svelte';
	import ToolCallRow from './ToolCallRow.svelte';
	import { pairToolCalls, resultFoldedIn } from '$lib/tool-calls';
	import ConversationControls from './ConversationControls.svelte';
	import ConversationMetadata from './ConversationMetadata.svelte';
	import ConversationOverlay from './ConversationOverlay.svelte';
	import MessageNavMap from './MessageNavMap.svelte';
	import { createSlidingWindow } from '$lib/slidingWindow.svelte';
	import ProviderBadge from './ProviderBadge.svelte';
	import { isMessageVisible } from '$lib/message-filters';
	import ConversationLoadBar from './ConversationLoadBar.svelte';
	import ConversationFind, { type FoundMessage } from './ConversationFind.svelte';
	import { resumeCommand as resumeCommandFor } from '$lib/resume-command';

	interface Props {
		entry: HistoryEntry;
		conversation: Conversation | null;
		searchQuery?: string;
		/** Why the conversation could not be read. */
		loadError?: string | null;
		onretry?: () => void;
		onclose: () => void;
		onconversation?: (conversation: Conversation) => void;
	}

	let { entry, conversation, searchQuery, loadError = null, onretry, onclose, onconversation }: Props = $props();

	let messagesContainer = $state<HTMLDivElement>(undefined!);
	let hasScrolledToBottom = $state(false);
	let showTools = $state(false);
	let showThinking = $state(true);
	let copied = $state(false);
	// The navigation map indexes every milestone in a transcript. Keep the
	// message viewport responsive while that secondary sidebar is prepared.
	let navMapReady = $state(false);

	const sw = createSlidingWindow();
	let found = $state<FoundMessage | null>(null);
	let target = $derived({ sessionId: entry.sessionId, provider: entry.provider });

	// Null for a harness without a known resume command: its ID is offered instead.
	let resumeCommand = $derived(resumeCommandFor(entry.provider, entry.sessionId, entry.project));

	let visibleMessages = $derived.by(() => {
		if (!conversation) return [];
		return sw.sliceMessages(conversation.messages);
	});

	let toolPairing = $derived(pairToolCalls(conversation?.messages));

	onMount(() => {
		const navMapFrame = requestAnimationFrame(() => {
			navMapReady = true;
		});
		return () => cancelAnimationFrame(navMapFrame);
	});

	function handleScroll() {
		if (!messagesContainer || !conversation) return;
		sw.handleScroll(messagesContainer, conversation.messages.length);
	}

	async function onExpandToIndex(index: number) {
		if (!messagesContainer || !conversation) return;
		await sw.scrollToIndex(index, messagesContainer, conversation.messages.length);
	}

	$effect(() => {
		if (conversation && conversation.messages.length > 0 && messagesContainer) {
			if (!hasScrolledToBottom) {
				// Case-insensitive phrase match — consistent with deep_search defaults.
				const needle = searchQuery?.toLowerCase();
				const matchIndex = needle
					? conversation.messages.findIndex(
						(m) => (m.messageType === 'User' || m.messageType === 'Assistant') &&
							m.content.toLowerCase().includes(needle)
					)
					: -1;
				if (matchIndex >= 0) {
					sw.reset(conversation.messages.length, Math.max(0, matchIndex - 10));
				} else {
					sw.reset(conversation.messages.length);
				}
				tick().then(() => {
					if (matchIndex >= 0) {
						scrollToMessageIndex(matchIndex);
					} else {
						messagesContainer.scrollTop = messagesContainer.scrollHeight;
					}
					hasScrolledToBottom = true;
				});
			}
		}
	});

	async function jumpToMessage(index: number) {
		if (!messagesContainer || !conversation) return;
		await sw.scrollToIndex(index, messagesContainer, conversation.messages.length, { behavior: 'auto', block: 'center' });
	}

	async function scrollToMessageIndex(index: number) {
		if (!messagesContainer || !conversation) return;
		sw.expandToIndex(index, conversation.messages.length);
		await tick();
		const target = messagesContainer.querySelector(`[data-msg-index="${index}"]`) as HTMLElement | null;
		if (target) {
			target.scrollIntoView({ block: 'center' });
			target.classList.add('search-highlight');
			// Don't remove the class — animation-fill-mode: forwards holds the
			// end state (no box-shadow), so removing it would cause a re-render blink.
		} else {
			// Fallback: the matched message might be hidden (tool/thinking toggle off)
			messagesContainer.scrollTop = messagesContainer.scrollHeight;
		}
	}

	async function handleClose() {
		await sw.clearBeforeClose(conversation?.messages.length ?? 0);
		onclose();
	}


	async function copyResumeCommand() {
		try {
			await navigator.clipboard.writeText(resumeCommand ?? entry.sessionId);
		} catch {
			return; // the text stays selectable in the chip
		}
		copied = true;
		setTimeout(() => {
			copied = false;
		}, 1500);
	}
</script>

<ConversationOverlay onclose={handleClose}>
	<!-- Header -->
	<header class="overlay-header" data-tauri-drag-region>
		<div class="header-left" data-tauri-drag-region>
			<div class="header-info">
				<div class="header-title">
					<ProviderBadge provider={entry.provider} surface={entry.surface} />
					<h2 id="overlay-title" class="project-name">{entry.customTitle || entry.codexTitle || entry.cursorTitle || entry.aiTitle || entry.projectName}</h2>
				</div>
				<div class="header-meta">
					<ConversationMetadata {...target} total={conversation?.messages.length ?? 0} start={sw.startIndex} end={sw.endIndex} />
				</div>
			</div>
		</div>

		<button
			type="button"
			class="resume-chip"
			class:copied
			onclick={copyResumeCommand}
			title={resumeCommand ? `Copy: ${resumeCommand}` : `Copy the session ID: ${entry.sessionId}`}
		>
			<span class="resume-label">{copied ? 'COPIED!' : resumeCommand ? 'RESUME' : 'SESSION ID'}</span>
			<code class="resume-cmd">{resumeCommand ?? entry.sessionId}</code>
		</button>

		<div class="header-actions">
			<ConversationControls
				{...target} bind:showTools bind:showThinking
				{onconversation} onclose={handleClose}
			/>
		</div>
	</header>
	<ConversationLoadBar {...target} />
	<ConversationFind
		messages={conversation?.messages ?? []}
		container={messagesContainer}
		{showTools}
		{showThinking}
		shownIn={toolPairing.callFor}
		bind:found
		onjump={jumpToMessage}
	/>

	<!-- Conversation Area -->
	<div class="conversation-area" bind:this={messagesContainer} onscroll={handleScroll}>
		{#if !conversation && loadError}
			<div class="loading-state" role="alert">
				<p>Could not load conversation</p>
				<p>{loadError}</p>
				{#if onretry}<button type="button" class="retry-conversation" onclick={onretry}>RETRY</button>{/if}
			</div>
		{:else if !conversation}
			<div class="loading-state">
				<p>Loading conversation...</p>
			</div>
		{:else if conversation.messages.length === 0}
			<div class="empty-state">
				<div class="empty-icon">
					<svg width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5">
						<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
					</svg>
				</div>
				<p>No messages found</p>
			</div>
		{:else}
			<div class="messages">
				{#if sw.startIndex > 0}
					<div class="load-more-indicator">
						{sw.startIndex} earlier messages
					</div>
				{/if}
				{#each visibleMessages as message, i (sw.startIndex + i)}
					{@const index = sw.startIndex + i}
					{#if isMessageVisible(message, showTools, showThinking) && !resultFoldedIn(toolPairing, index, sw.startIndex)}
						<div data-msg-index={index}>
							{#if message.messageType === 'ToolUse' || message.messageType === 'ToolResult'}
								{@const resultIndex = toolPairing.resultFor.get(index)}
								<ToolCallRow
									{message}
									result={resultIndex !== undefined ? conversation.messages[resultIndex] : null}
									projectPath={entry.project}
									run={toolPairing.runStarts.get(index) ?? null}
									last={toolPairing.runEnds.has(index)}
									find={found?.index === index ? found.phrase : null}
								/>
							{:else}
								<MessageBubble {message} />
							{/if}
						</div>
					{/if}
				{/each}
			</div>
		{/if}
	</div>

	{#snippet sidebar()}
		<!-- Desktop: sidebar nav -->
		<div class="nav-map-side nav-desktop" in:scale={{ start: 0.95, duration: 300, easing: quintOut }}>
			{#if navMapReady}
				<MessageNavMap {conversation} projectPath={entry.project} scrollContainer={messagesContainer} bind:showTools bind:showThinking {onExpandToIndex} embedded />
			{/if}
		</div>
	{/snippet}

	{#snippet mobileNav()}
		{#if navMapReady}
			<MessageNavMap {conversation} projectPath={entry.project} scrollContainer={messagesContainer} bind:showTools bind:showThinking {onExpandToIndex} />
		{/if}
	{/snippet}
</ConversationOverlay>

<style>
	.nav-map-side.nav-desktop {
		flex-shrink: 0;
		width: 240px;
		height: 100%;
		display: flex;
		flex-direction: column;
		background: var(--bg-card);
		border: 0;
		border-left: 1px solid var(--border-default);
		pointer-events: auto;
	}

	/* Header */
	.overlay-header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: var(--space-md);
		padding: var(--space-lg) var(--space-xl);
		border-bottom: 1px solid var(--border-default);
	}

	.header-left {
		display: flex;
		align-items: center;
		gap: var(--space-md);
		flex-shrink: 0;
	}

	.header-info {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}

	.header-title {
		display: flex;
		align-items: center;
		gap: var(--space-md);
	}

	.project-name {
		font-family: var(--font-sans);
		font-size: 16px;
		font-weight: 600;
		color: var(--text-primary);
		margin: 0;
		letter-spacing: -0.005em;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		max-width: 300px;
	}

	.header-meta {
		--cost-text-transform: none;
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		font-family: var(--font-mono);
		font-size: 12px;
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	/* Resume chip */
	.resume-chip {
		flex: 1;
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		background: rgba(255, 255, 255, 0.04);
		border: 1px solid var(--border-default);
		padding: var(--space-xs) var(--space-md);
		cursor: pointer;
		text-align: left;
		min-width: 0;
		transition: border-color var(--transition-fast);
		pointer-events: auto;
	}

	.resume-chip:hover {
		border-color: var(--accent-green);
	}

	.resume-chip.copied {
		border-color: var(--accent-green);
	}

	.resume-label {
		font-family: var(--font-pixel);
		font-size: 9px;
		color: var(--accent-green);
		letter-spacing: 0.1em;
		flex-shrink: 0;
	}

	.resume-cmd {
		font-family: var(--font-mono);
		font-size: 11px;
		color: var(--text-secondary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.header-actions {
		display: flex;
		align-items: center;
		gap: var(--space-xs);
		flex-shrink: 0;
	}

	.conversation-area {
		flex: 1;
		overflow-y: auto;
		padding: var(--space-xl);
	}

	.messages {
		display: flex;
		flex-direction: column;
	}

	.load-more-indicator {
		text-align: center;
		padding: var(--space-md) 0;
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
		opacity: 0.6;
	}

	/* Flash highlight for the matched search result message.
	   animation-fill-mode: forwards keeps the end state (no box-shadow)
	   so removing the class isn't needed and avoids a re-render blink. */
	.messages :global([data-msg-index].search-highlight .message-bubble) {
		animation: search-flash 2s ease-out forwards;
	}

	@keyframes search-flash {
		0%, 15% {
			box-shadow: inset 0 0 0 1px var(--text-primary);
		}
		100% {
			box-shadow: none;
		}
	}

	.retry-conversation { padding: 8px 12px; border: 1px solid var(--border-default); border-radius: var(--radius-sm); background: var(--bg-elevated); color: var(--text-primary); font: 11px var(--font-mono); cursor: pointer; }

	.loading-state,
	.empty-state {
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		height: 100%;
		gap: var(--space-md);
		color: var(--text-muted);
	}

	.empty-icon {
		opacity: 0.3;
		margin-bottom: var(--space-sm);
	}

	/* ── Mobile Responsive ─────────────────────────────────────── */
	@media (max-width: 768px) {
		/* Hide the desktop sidebar nav on mobile */
		.nav-map-side.nav-desktop {
			display: none;
		}

		.overlay-header {
			padding: var(--space-md) var(--space-md);
			gap: var(--space-sm);
			flex-wrap: wrap;
		}

		.header-left {
			min-width: 0;
		}

		.project-name {
			font-size: 13px;
			max-width: none;
		}

		.header-meta {
			flex-wrap: wrap;
			font-size: 11px;
			gap: var(--space-xs);
		}

		.resume-chip {
			order: 3;
			width: 100%;
			flex-basis: 100%;
		}

		.header-actions {
			flex-shrink: 0;
		}

		.conversation-area {
			padding: var(--space-md);
			padding-bottom: 72px; /* Space for FAB */
		}
	}
</style>
