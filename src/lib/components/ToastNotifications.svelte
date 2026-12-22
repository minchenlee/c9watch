<script lang="ts">
	import { dismissNotification, holdNotification, inAppNotifications, releaseNotification } from '$lib/stores/sessions';
</script>

{#if $inAppNotifications.length > 0}
	<div class="toast-container">
		{#each $inAppNotifications as notif (notif.id)}
			<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
			<div
				class="toast"
				role="alert"
				onmouseenter={() => holdNotification(notif.id)}
				onmouseleave={() => releaseNotification(notif.id)}
				onfocusin={() => holdNotification(notif.id)}
				onfocusout={() => releaseNotification(notif.id)}
			>
				<div class="toast-text">
					<div class="toast-title">{notif.title}</div>
					<div class="toast-body">{notif.body}</div>
					{#if notif.action}
						{@const action = notif.action}
						<button type="button" class="toast-action" onclick={() => { dismissNotification(notif.id); action.run(); }}>{action.label}</button>
					{/if}
				</div>
				<button type="button" class="toast-close" aria-label="Dismiss" title="Dismiss" onclick={() => dismissNotification(notif.id)}>✕</button>
			</div>
		{/each}
	</div>
{/if}

<style>
	.toast-container {
		position: fixed;
		top: 16px;
		right: 16px;
		z-index: 10000;
		display: flex;
		flex-direction: column;
		gap: 8px;
		max-width: 360px;
	}

	.toast {
		background: var(--bg-elevated);
		border: 1px solid var(--status-input);
		padding: 12px 8px 12px 16px;
		display: flex;
		align-items: flex-start;
		gap: 8px;
		animation: toast-in 0.2s linear;
	}

	@keyframes toast-in {
		from {
			opacity: 0;
			transform: translateY(-8px);
		}
		to {
			opacity: 1;
			transform: translateY(0);
		}
	}

	.toast-text {
		flex: 1;
		min-width: 0;
	}

	.toast-close {
		flex-shrink: 0;
		width: 24px;
		height: 20px;
		font-size: 11px;
		color: var(--text-muted);
	}

	.toast-close:hover {
		color: var(--text-primary);
	}

	.toast-action {
		margin-top: 8px;
		padding: 4px 10px;
		border: 1px solid var(--border-default);
		font-family: var(--font-mono, monospace);
		font-size: 11px;
		color: var(--text-primary);
	}

	.toast-action:hover {
		border-color: var(--text-muted);
	}

	.toast-title {
		font-family: var(--font-pixel, monospace);
		font-size: 12px;
		font-weight: 600;
		color: var(--text-primary);
		text-transform: uppercase;
		letter-spacing: 0.05em;
		margin-bottom: 4px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.toast-body {
		font-family: var(--font-mono, monospace);
		font-size: 12px;
		color: var(--text-secondary);
		line-height: 1.4;
		overflow-wrap: anywhere;
	}
</style>
