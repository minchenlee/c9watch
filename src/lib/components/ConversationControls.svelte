<script lang="ts">
	import Icon from '$lib/components/ui/Icon.svelte';
	import { onDestroy } from 'svelte';
	import type { Conversation, SessionProvider } from '$lib/types';
	import { providerSessionKey } from '$lib/provider';
	import {
		conversationLoad, isSessionLoading, isToolsLoading, loadToolsConversation, toolsLoadedFor
	} from '$lib/stores/conversation-loader';

	interface Props {
		sessionId: string;
		provider?: SessionProvider;
		showTools: boolean;
		showThinking: boolean;
		onconversation?: (conversation: Conversation) => void;
		onclose: () => void;
	}

	let {
		sessionId, provider, showTools = $bindable(), showThinking = $bindable(), onconversation, onclose
	}: Props = $props();
	let sessionKey = $derived(providerSessionKey(provider, sessionId));
	let sessionLoading = $derived(isSessionLoading(sessionId, provider, $conversationLoad));
	let toolsLoading = $derived(isToolsLoading(sessionId, provider, $conversationLoad));
	let disposed = false;
	onDestroy(() => { disposed = true; });

	$effect(() => {
		sessionKey;
		showTools = false;
	});

	async function toggleTools() {
		if (sessionLoading) return;
		const key = sessionKey;
		const next = !showTools;
		const isCurrent = () => !disposed && sessionKey === key;
		if (next && $toolsLoadedFor !== key) {
			const loaded = await loadToolsConversation(
				{ sessionId, provider }, isCurrent, (conversation) => onconversation?.(conversation)
			);
			if (!loaded) return;
		}
		if (isCurrent()) showTools = next;
	}
</script>

<button
	type="button"
	class="header-button toggle-thinking"
	class:active={showThinking}
	onclick={() => showThinking = !showThinking}
	title={showThinking ? "Hide Thinking" : "Show Thinking"}
>
	<span><Icon name="thinking" size={15} /></span>
</button>
<button
	type="button"
	class="header-button toggle-tools"
	class:active={showTools && !toolsLoading}
	class:loading={toolsLoading}
	disabled={sessionLoading}
	onclick={toggleTools}
	title={toolsLoading ? "Loading tools" : sessionLoading ? "Loading conversation" : showTools ? "Hide Tools" : "Show Tools"}
>
	<span><Icon name="tools" size={15} /></span>
</button>
<div class="header-divider"></div>
<button type="button" class="close-button" onclick={onclose} aria-label="Close">
	<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
		<line x1="18" y1="6" x2="6" y2="18" />
		<line x1="6" y1="6" x2="18" y2="18" />
	</svg>
</button>

<style>
	.header-button,
	.close-button {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 32px;
		height: 32px;
		color: var(--text-muted);
		transition: color var(--transition-fast), background-color var(--transition-fast);
	}

	.header-button:hover {
		color: var(--text-primary);
	}

	.header-button:disabled {
		opacity: 1;
		cursor: default;
	}

	.header-button span {
		font-family: var(--font-mono);
		font-size: 14px;
	}

	.header-button.active.toggle-thinking {
		color: var(--text-primary);
		background: rgba(255, 255, 255, 0.1);
	}

	.header-button.active.toggle-tools {
		color: var(--text-primary);
		background: rgba(255, 255, 255, 0.1);
	}

	.header-button.loading.toggle-tools {
		color: var(--status-working-text);
		opacity: 1;
	}

	.header-button.loading.toggle-tools span {
		display: inline-block;
		animation: gear-spin 0.8s linear infinite;
	}

	@keyframes gear-spin {
		to {
			transform: rotate(360deg);
		}
	}

	.header-divider {
		width: 1px;
		height: 16px;
		background: var(--border-default);
		margin: 0 var(--space-sm);
	}

	.close-button:hover {
		color: var(--accent-red);
	}

	@media (max-width: 768px) {
		.header-divider {
			display: none;
		}

		.header-button,
		.close-button {
			width: 28px;
			height: 28px;
		}
	}
</style>
