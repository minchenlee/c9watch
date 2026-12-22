<script lang="ts">
	import type { Message } from '$lib/types';
	import { renderMarkdown } from '$lib/markdown';
	import { formatMessageTime } from '$lib/time-utils';
	import { agentMessageParts, agentMessageSenders } from '$lib/agent-message';

	interface Props {
		message: Message;
	}

	let { message }: Props = $props();

	let isUser = $derived(message.messageType === 'User');
	let isAssistant = $derived(message.messageType === 'Assistant');
	let isThinking = $derived(message.messageType === 'Thinking');
	let isToolUse = $derived(message.messageType === 'ToolUse');
	let isToolResult = $derived(message.messageType === 'ToolResult');
	let isSystem = $derived(message.messageType === 'System');

	// A user turn another agent sent (Herdr Core, teammates, cross-session):
	// the transcript records it as input, the bubble names who sent it.
	let agentParts = $derived(agentMessageParts(message));
	let agentSenders = $derived(agentParts ? agentMessageSenders(agentParts) : []);

	let roleLabel = $derived.by(() => {
		switch (message.messageType) {
			case 'User':
				return agentParts ? 'Agent message' : 'You';
			case 'Assistant':
				return 'Agent';
			case 'Thinking':
				return 'Thinking';
			case 'ToolUse':
				return 'Tool';
			case 'ToolResult':
				return 'Result';
			case 'System':
				return 'System';
			default:
				return 'Unknown';
		}
	});

	let roleIcon = $derived.by(() => {
		switch (message.messageType) {
			case 'User':
				return agentParts ? '⇄' : '→';
			case 'Assistant':
				return '◆';
			case 'Thinking':
				return '◇';
			case 'ToolUse':
				return '⚙';
			case 'ToolResult':
				return '↩';
			case 'System':
				return '◈';
			default:
				return '•';
		}
	});

	let renderedContent = $derived(
		message.content ? renderMarkdown(message.content, { codeDots: true }) : ''
	);
</script>

<div
	class="message-bubble"
	class:user={isUser && !agentParts}
	class:agent-message={!!agentParts}
	class:assistant={isAssistant}
	class:thinking={isThinking}
	class:tool-use={isToolUse}
	class:tool-result={isToolResult}
	class:system={isSystem}
>
	<div class="message-header">
		<span class="message-icon">{roleIcon}</span>
		<span class="message-role">{roleLabel}</span>
		{#if agentParts && agentSenders.length === 1}
			<span class="sender-from">from</span>
			<span class="sender-name" title={agentParts[0].address}>{agentSenders[0]}</span>
		{/if}
		<span class="message-time">{formatMessageTime(message.timestamp)}</span>
	</div>

	{#if message.images?.length}
		<div class="message-images">
			{#each message.images as img}
				<img src="data:{img.mediaType};base64,{img.data}" alt="Attached screenshot" class="attached-image" />
			{/each}
		</div>
	{/if}

	{#if agentParts}
		{#each agentParts as part, i (i)}
			{#if agentSenders.length > 1}
				<div class="sender-line"><span class="sender-from">from</span> <span class="sender-name" title={part.address}>{part.from}</span></div>
			{/if}
			<div class="message-content agent-part">
				{@html renderMarkdown(part.body, { codeDots: true })}
			</div>
		{/each}
	{:else if message.content}
		<div class="message-content">
			{#if isAssistant || isUser}
				{@html renderedContent}
			{:else}
				{message.content}
			{/if}
		</div>
	{/if}
</div>

<style>
	.message-bubble {
		margin: var(--space-sm) 0;
		padding: var(--space-md) var(--space-lg);
		max-width: 100%;
		border-left: 1px solid var(--border-default);
		transition: background var(--transition-fast);
		/* The overlay owns entry motion through the visibility-safe transitions.
		   A second CSS fade could freeze this bubble at opacity 0 in WebKit. */
	}

	.message-bubble:hover {
		background: rgba(255, 255, 255, 0.02);
	}

	.message-bubble.user {
		border-left: 2px solid var(--text-primary);
		background: rgba(255, 255, 255, 0.04);
	}

	.message-bubble.assistant {
		border-left-color: var(--border-default);
	}

	.message-bubble.thinking {
		border-left: 1px dashed var(--border-default);
	}

	.message-bubble.tool-use {
		border-left: 1px solid var(--status-input);
		background: rgba(0, 255, 136, 0.02);
	}

	.message-bubble.tool-result {
		border-left-color: var(--text-muted);
		background: rgba(255, 255, 255, 0.01);
		opacity: 0.6;
	}

	.message-bubble.system {
		border-left: 1px solid var(--accent-purple);
		background: color-mix(in srgb, var(--accent-purple) 5%, transparent);
	}

	.message-bubble.agent-message {
		border-left: 2px solid var(--text-muted);
		background: rgba(255, 255, 255, 0.01);
	}

	.message-bubble.agent-message .message-role {
		color: var(--text-secondary);
	}

	.sender-from,
	.sender-name {
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
	}

	.sender-name {
		color: var(--text-primary);
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.sender-line {
		margin-bottom: var(--space-xs);
	}

	.agent-part + .sender-line {
		margin-top: var(--space-md);
	}

	.message-header {
		display: flex;
		align-items: center;
		gap: var(--space-sm);
		margin-bottom: var(--space-sm);
	}

	.message-icon {
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
	}

	.message-role {
		font-family: var(--font-mono);
		font-weight: 500;
		font-size: 12px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.1em;
	}

	.message-bubble.user .message-role {
		color: var(--text-primary);
	}

	.message-bubble.thinking .message-content {
		color: var(--text-muted);
		font-size: 14px;
	}

	.message-bubble.tool-use .message-role {
		color: var(--status-input);
	}

	.message-bubble.system .message-role {
		color: var(--status-working-text);
	}

	.message-time {
		margin-left: auto;
		font-size: 12px;
		color: var(--text-muted);
		font-family: var(--font-mono);
		letter-spacing: 0.05em;
	}

	.message-content {
		color: var(--text-body);
		font-size: 15px;
		line-height: 1.6;
		white-space: normal;
		word-wrap: break-word;
	}

	/* A comfortable line length; code blocks and tables may use the full width. */
	.message-content > :global(p),
	.message-content > :global(ul),
	.message-content > :global(ol),
	.message-content > :global(blockquote) {
		max-width: 84ch;
	}

	.message-content :global(p) {
		margin: 0 0 var(--space-md) 0;
	}

	.message-content :global(p:last-child) {
		margin-bottom: 0;
	}

	.message-content :global(h1),
	.message-content :global(h2),
	.message-content :global(h3),
	.message-content :global(h4) {
		color: var(--text-primary);
		font-weight: 600;
		margin: var(--space-lg) 0 var(--space-sm) 0;
		line-height: 1.2;
	}

	.message-content :global(h1) { font-size: 18px; }
	.message-content :global(h2) { font-size: 17px; }
	.message-content :global(h3) { font-size: 16px; }
	.message-content :global(h4) { font-size: 15px; }

	.message-content :global(.code-block-wrapper) {
		margin: var(--space-md) 0;
		border: 1px solid var(--border-default);
		background: var(--bg-elevated);
	}

	.message-content :global(.code-header) {
		display: flex;
		justify-content: space-between;
		align-items: center;
		padding: var(--space-xs) var(--space-md);
		border-bottom: 1px solid var(--border-muted);
		background: var(--bg-card);
	}

	.message-content :global(.code-lang) {
		font-family: var(--font-mono);
		font-size: 12px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.1em;
	}

	.message-content :global(.code-actions) {
		display: flex;
		gap: 4px;
	}

	.message-content :global(.code-dot) {
		width: 4px;
		height: 4px;
		background: var(--border-default);
	}

	.message-content :global(pre) {
		margin: 0;
		padding: var(--space-md);
		overflow-x: auto;
		background: transparent;
	}

	.message-content :global(code) {
		font-family: var(--font-mono);
		font-size: 14px;
		background: var(--bg-elevated);
		padding: 2px 4px;
		color: var(--text-primary);
	}

	.message-content :global(pre code) {
		padding: 0;
		background: transparent;
		display: block;
		line-height: 1.5;
		white-space: pre;
	}

	.message-content :global(ul),
	.message-content :global(ol) {
		margin: 0 0 var(--space-md) var(--space-lg);
		padding: 0;
	}

	.message-content :global(li) {
		margin-bottom: var(--space-xs);
		padding-left: 4px;
	}

	.message-content :global(li::marker) {
		color: var(--text-muted);
		font-family: var(--font-mono);
		font-size: 13px;
	}

	.message-content :global(blockquote) {
		margin: var(--space-md) 0;
		padding: var(--space-sm) var(--space-md);
		border-left: 2px solid var(--border-default);
		background: var(--bg-elevated);
		color: var(--text-secondary);
		font-style: italic;
	}

	.message-content :global(hr) {
		border: 0;
		border-top: 1px solid var(--border-muted);
		margin: var(--space-lg) 0;
	}

	.message-content :global(strong),
	.message-content :global(b) {
		font-weight: 600;
		color: var(--text-primary);
	}

	.message-content :global(em),
	.message-content :global(i) {
		font-style: italic;
		color: var(--text-primary);
	}

	.message-content :global(a) {
		color: var(--text-primary);
		text-decoration: underline;
		text-decoration-color: var(--text-muted);
		text-underline-offset: 2px;
	}

	.message-content :global(a:hover) {
		text-decoration-color: currentColor;
	}

	.message-images {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-sm);
		margin-bottom: var(--space-sm);
	}

	.attached-image {
		max-width: 100%;
		max-height: 400px;
		border: 1px solid var(--border-default);
		object-fit: contain;
	}

	.message-bubble.user .message-content {
		color: var(--text-primary);
	}

	.message-bubble.system .message-content {
		color: var(--text-muted);
		font-family: var(--font-mono);
		font-size: 13px;
	}

	.message-bubble.tool-use .message-content,
	.message-bubble.tool-result .message-content {
		color: var(--text-muted);
		max-height: 250px;
		overflow-y: auto;
		white-space: pre-wrap;
		font-family: var(--font-mono);
		font-size: 13px;
		background: var(--bg-elevated);
		padding: var(--space-sm);
		border: 1px solid var(--border-muted);
	}
</style>
