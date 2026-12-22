<script lang="ts">
	import type { Session } from '$lib/types';
	import { pendingRequest } from '$lib/pending-request';
	import { canSessionAction, sessionReturnKind } from '$lib/provider';
	import { waitingForLabel } from '$lib/session-utils';
	import ToolCallRow from './ToolCallRow.svelte';

	/**
	 * What the session is stopped on, under the conversation: the command,
	 * edit or question its terminal shows. It is answered there; c9watch
	 * only takes you to it.
	 */
	interface Props {
		session: Session;
		projectPath?: string | null;
		onopen?: () => void;
	}

	let { session, projectPath = null, onopen }: Props = $props();

	let request = $derived(pendingRequest(session));
	let tool = $derived(session.waitingFor?.kind === 'approval' ? session.waitingFor.tool : null);
	let heading = $derived(
		request?.kind === 'question' ? 'Asks you'
		: request || tool ? `Wants your approval: ${request?.tool ?? tool}`
		: null
	);
	let openLabel = $derived.by(() => {
		if (!canSessionAction(session, 'open')) return null;
		switch (sessionReturnKind(session)) {
			case 'native': return 'Answer in terminal';
			case 'project': return 'Open project';
			default: return 'Open app';
		}
	});
</script>

{#if heading}
	<section class="pending" aria-label={waitingForLabel(session.waitingFor) ?? 'Waiting for you'}>
		<div class="pending-head">
			<span class="pending-title">{heading}</span>
			{#if openLabel}<button type="button" class="pending-open" onclick={() => onopen?.()}>{openLabel}</button>{/if}
		</div>
		{#if request}
			<div class="pending-body">
				{#if request.kind === 'question'}
					{#each request.questions as question, q (q)}
						<div class="question">
							<p class="question-text">{question.text}</p>
							{#if question.options.length > 0}
								<ol>
									{#each question.options as option, i (i)}
										<li><span class="option-label">{option.label}</span>{#if option.description}<span class="option-note">{option.description}</span>{/if}</li>
									{/each}
								</ol>
							{/if}
							{#if question.multiple}<p class="option-note">You can pick more than one.</p>{/if}
						</div>
					{/each}
				{:else}
					<ToolCallRow message={request.message} {projectPath} open />
				{/if}
			</div>
		{/if}
	</section>
{/if}

<style>
	.pending {
		flex-shrink: 0;
		display: flex;
		flex-direction: column;
		max-height: 45%;
		border-top: 1px solid var(--status-permission);
		background: var(--bg-elevated);
	}

	.pending-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-md);
		padding: var(--space-md) var(--space-xl);
	}

	.pending-title { font-size: 13px; font-weight: 600; color: var(--status-permission); }

	.pending-open {
		flex-shrink: 0;
		padding: 6px 12px;
		border-radius: var(--radius-md);
		background: var(--text-primary);
		color: var(--bg-base);
		font-family: var(--font-mono);
		font-size: 11px;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.06em;
	}

	.pending-open:hover { background: var(--text-secondary); }
	.pending-body { overflow-y: auto; padding: 0 var(--space-xl) var(--space-lg); }
	.question + .question { margin-top: var(--space-lg); }
	.question-text { font-size: 15px; color: var(--text-primary); }
	ol { margin: var(--space-sm) 0 0; padding-left: 20px; color: var(--text-secondary); }
	li { padding: 2px 0; }
	.option-label { color: var(--text-primary); }
	.option-note { font-size: 13px; color: var(--text-secondary); }
	.option-label + .option-note::before { content: ' — '; }
</style>
