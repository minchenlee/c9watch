<script lang="ts">
	import type { Session } from '$lib/types';
	import { resumeCommand } from '$lib/resume-command';
	import { showInAppNotification } from '$lib/stores/sessions';

	/** Above a conversation whose session ended while it was open. */
	let { session, onclose }: { session: Session; onclose: () => void } = $props();

	let command = $derived(resumeCommand(session.provider, session.id, session.projectPath));

	async function copy() {
		if (!command) return;
		try {
			await navigator.clipboard.writeText(command);
			showInAppNotification('Resume command copied', command);
		} catch {
			showInAppNotification('Could not copy', command);
		}
	}
</script>

<div class="ended" role="status">
	<span>This session has ended. You are reading its last state.</span>
	{#if command}<button type="button" onclick={copy}>Copy resume command</button>{/if}
	<button type="button" onclick={onclose}>Close</button>
</div>

<style>
	.ended {
		flex-shrink: 0;
		display: flex;
		align-items: center;
		gap: var(--space-md);
		padding: var(--space-sm) var(--space-xl);
		border-bottom: 1px solid var(--border-default);
		background: var(--bg-elevated);
		font-size: 13px;
		color: var(--text-description);
	}

	.ended span { flex: 1; }
	button { padding: 4px 10px; border: 1px solid var(--border-default); border-radius: var(--radius-md); font-size: 12px; color: var(--text-primary); }
	button:hover { border-color: var(--text-muted); }
</style>
