<script lang="ts">
	import type { TimelineEvent, TimelineSource, TimelineStatus } from '$lib/types';
	import { formatDurationMs } from '$lib/time-utils';
	import type { InspectorTabId, JsonRow, TimelineInspectorModel } from '$lib/timeline';

	interface Props {
		event: TimelineEvent | null;
		model: TimelineInspectorModel | null;
		source?: TimelineSource;
		tab?: InspectorTabId;
		open?: boolean;
		docked?: boolean;
		onOpenConversation?: () => void;
	}

	let {
		event,
		model,
		source,
		tab = $bindable('summary'),
		open = $bindable(false),
		docked = false,
		onOpenConversation
	}: Props = $props();

	let activeTab = $derived.by((): InspectorTabId => {
		if (!model) return 'summary';
		return model.tabs.includes(tab) ? tab : 'summary';
	});

	function statusLabel(status: TimelineStatus): string {
		return status === 'neutral' ? 'Recorded' : status.charAt(0).toUpperCase() + status.slice(1);
	}

	function selectTab(next: InspectorTabId) {
		tab = next;
	}
</script>

{#snippet structuredBlock(tree: JsonRow[] | null, text: string)}
	{#if tree}
		<div class="json-tree">
			{#each tree as row}
				<div class="json-row" style="padding-left: {row.depth * 12}px">
					{#if row.key}<span class="json-key">{row.key}</span>{/if}
					<span class={`json-${row.kind}`}>{row.value}</span>
				</div>
			{/each}
		</div>
	{:else}
		<pre>{text}</pre>
	{/if}
{/snippet}

{#snippet timingBlock(current: TimelineInspectorModel)}
	<dl>
		<div><dt>Started</dt><dd>{current.startedLabel}</dd></div>
		<div><dt>Duration</dt><dd>{current.durationMs != null ? formatDurationMs(current.durationMs) : event?.status === 'running' ? 'In progress' : '—'}</dd></div>
		<div><dt>Source</dt><dd>{current.timingSource}</dd></div>
	</dl>
{/snippet}

<aside class="event-inspector" class:open class:docked role="region" aria-labelledby="timeline-inspector-heading">
	<div class="inspector-heading">
		<div class="inspector-title">
			<h2 id="timeline-inspector-heading" class:is-chrome={docked || !event}>
				{#if docked || !event}
					Event
				{:else}
					{event?.title}
				{/if}
			</h2>
			{#if event && model && !docked}
				<span class={`event-kind ${event.category}`}>{model.kindLabel}</span>
			{/if}
		</div>
		<div class="inspector-actions">
			<span class="source-badge">{source === 'conversationFallback' ? 'Partial' : 'Recorded'}</span>
			{#if !docked}
				<button
					type="button"
					class="inspector-toggle"
					aria-expanded={open}
					aria-controls="timeline-inspector-body"
					aria-label={open ? 'Collapse event detail' : 'Expand event detail'}
					onclick={() => (open = !open)}
				><span aria-hidden="true">⌃</span></button>
			{/if}
		</div>
	</div>
	{#if event && model}
		<div class="inspector-tabs" role="tablist" aria-label="Event inspector sections">
			{#each model.tabs as inspectorTab}
				<button
					type="button"
					role="tab"
					id={`inspector-tab-${inspectorTab}`}
					aria-selected={activeTab === inspectorTab}
					aria-controls={`inspector-panel-${inspectorTab}`}
					tabindex={activeTab === inspectorTab ? 0 : -1}
					class:active={activeTab === inspectorTab}
					onclick={() => selectTab(inspectorTab)}
				>{inspectorTab}</button>
			{/each}
		</div>
	{/if}
	<div id="timeline-inspector-body" class="inspector-body">
		{#if event && model}
			<div class="inspector-content">
				{#if activeTab === 'summary'}
					<div id="inspector-panel-summary" role="tabpanel" aria-labelledby="inspector-tab-summary">
						<details class="inspect-block" open>
							<summary>Metadata</summary>
							<dl>
								<div><dt>Kind</dt><dd><span class={`event-kind ${event.category} ${model.kindLabel.toLowerCase()}`}>{model.kindLabel}</span></dd></div>
								<div><dt>Title</dt><dd>{event.title}</dd></div>
								<div><dt>Hierarchy</dt><dd>{model.hierarchy}</dd></div>
								<div><dt>Status</dt><dd class={`status-${event.status}`}><span></span>{statusLabel(event.status)}</dd></div>
								<div><dt>Actor</dt><dd>{event.actorLabel}</dd></div>
								{#if event.toolName}<div><dt>Tool</dt><dd>{event.toolName}</dd></div>{/if}
							</dl>
						</details>

						{#if model.contentText}
							<details class="inspect-block" open>
								<summary>Content</summary>
								<pre>{model.contentText}</pre>
							</details>
						{/if}

						{#if model.payloadText}
							<details class="inspect-block" open>
								<summary>Payload</summary>
								{@render structuredBlock(model.payloadTree, model.payloadText)}
							</details>
						{/if}

						{#if model.resultText}
							<details class="inspect-block" open>
								<summary>{event.status === 'error' ? 'Result · error' : 'Result'}</summary>
								{@render structuredBlock(model.resultTree, model.resultText)}
							</details>
						{/if}

						<details class="inspect-block">
							<summary>Timing</summary>
							{@render timingBlock(model)}
						</details>

						{#if event.conversationIndex != null}
							<button type="button" class="conversation-link" onclick={() => onOpenConversation?.()}>
								Open in conversation <span aria-hidden="true">↗</span>
							</button>
						{/if}
					</div>
				{:else if activeTab === 'payload' && model.payloadText}
					<div id="inspector-panel-payload" role="tabpanel" aria-labelledby="inspector-tab-payload">
						{@render structuredBlock(model.payloadTree, model.payloadText)}
						{#if event.files?.length}
							<section class="inspect-files">
								<h4>{event.inferred ? 'Recorded paths' : 'Files'}</h4>
								<ul class="file-list">
									{#each event.files as file}<li title={file}>{file}</li>{/each}
								</ul>
								{#if event.inferred}<p class="inference-note">From tool arguments; this does not prove the final filesystem state.</p>{/if}
							</section>
						{/if}
					</div>
				{:else if activeTab === 'result' && model.resultText}
					<div id="inspector-panel-result" role="tabpanel" aria-labelledby="inspector-tab-result">
						{@render structuredBlock(model.resultTree, model.resultText)}
					</div>
				{:else if activeTab === 'schema' && model.schema}
					<div id="inspector-panel-schema" role="tabpanel" aria-labelledby="inspector-tab-schema">
						<dl class="schema-meta">
							<div><dt>Tool</dt><dd>{model.schema.name}</dd></div>
						</dl>
						<p class="schema-copy">{model.schema.description}</p>
						<p class="inference-note">c9watch's short description of this tool, not a provider schema.</p>
					</div>
				{:else}
					<div id="inspector-panel-timing" role="tabpanel" aria-labelledby="inspector-tab-timing">
						{@render timingBlock(model)}
					</div>
				{/if}
			</div>
		{:else}
			<div class="inspector-empty"><p class="state-msg">Select an event to inspect</p></div>
		{/if}
	</div>
</aside>

<style>
	.event-inspector {
		--timeline-inspector-peek: 40px;
		display: flex;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
		border-left: 1px solid var(--border-default);
		background: var(--bg-card);
	}

	.event-inspector.docked {
		flex: 1;
		height: 100%;
		border-left: 0;
	}

	.inspector-heading {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-sm);
		height: 32px;
		min-height: 32px;
		padding: 0 var(--space-lg);
		border-bottom: 1px solid var(--border-default);
		color: var(--text-primary);
	}

	.event-inspector.docked .inspector-heading {
		height: auto;
		min-height: 0;
		padding: var(--space-sm) var(--space-lg);
	}

	.inspector-title,
	.inspector-actions { display: flex; align-items: center; gap: var(--space-sm); min-width: 0; }
	.inspector-title h2 {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-family: var(--font-mono);
		font-size: 13px;
		font-weight: 500;
		letter-spacing: 0;
		color: var(--text-primary);
		text-transform: none;
	}
	.inspector-title h2.is-chrome {
		font-family: var(--font-pixel);
		font-size: 12px;
		letter-spacing: 0.1em;
		text-transform: uppercase;
		color: var(--text-muted);
	}
	.source-badge {
		padding: 2px 6px;
		border: 1px solid var(--border-default);
		background: var(--bg-elevated);
		font-family: var(--font-mono);
		font-size: 11px;
		font-weight: 500;
		line-height: 1.2;
		letter-spacing: 0.1em;
		color: var(--text-muted);
		text-transform: uppercase;
		white-space: nowrap;
	}
	.inspector-toggle { display: none; place-items: center; width: var(--timeline-inspector-peek); height: var(--timeline-inspector-peek); color: var(--text-secondary); }
	.inspector-toggle span { transition: transform var(--transition-normal); }
	.event-inspector.open .inspector-toggle span { transform: rotate(180deg); }
	.inspector-body { min-height: 0; flex: 1; overflow-y: auto; }
	.inspector-tabs {
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-md);
		padding: 0 var(--space-lg);
		border-bottom: 1px solid var(--border-default);
	}
	.inspector-tabs button {
		height: 32px;
		padding: 0;
		border: 0;
		border-bottom: 2px solid transparent;
		background: transparent;
		font-family: var(--font-pixel);
		font-size: 10px;
		letter-spacing: 0.08em;
		text-transform: uppercase;
		color: var(--text-muted);
		transition: color 80ms ease-out, border-bottom-color 80ms ease-out;
	}
	.inspector-tabs button:hover { color: var(--text-secondary); }
	.inspector-tabs button.active {
		color: var(--text-primary);
		border-bottom-color: var(--text-primary);
	}
	.inspector-content { padding: var(--space-lg); }
	.event-kind {
		display: inline-block;
		padding: 2px 6px;
		border: 1px solid color-mix(in srgb, currentColor 40%, transparent);
		background: color-mix(in srgb, currentColor 12%, transparent);
		font-family: var(--font-pixel);
		font-size: 10px;
		font-weight: 500;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.1em;
		white-space: nowrap;
	}
	.event-kind.command,
	.event-kind.tool { color: var(--status-input); }
	.event-kind.file { color: var(--accent-blue); }
	.event-kind.agent { color: var(--status-working); }
	.event-kind.attention,
	.event-kind.error,
	.event-kind.attn { color: var(--accent-red); }
	.event-kind.conversation,
	.event-kind.user { color: var(--text-primary); }
	.event-kind.assistant { color: var(--status-working); }
	.inspector-content dl { display: flex; flex-direction: column; gap: var(--space-md); }
	.inspector-content dl div { display: grid; grid-template-columns: 76px minmax(0, 1fr); gap: var(--space-sm); }
	.inspector-content dt,
	.inspect-block summary,
	.inspect-files h4 {
		font-family: var(--font-pixel);
		font-size: 10px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.08em;
	}
	.inspector-content dd { min-width: 0; margin: 0; font-family: var(--font-mono); font-size: 12px; color: var(--text-secondary); overflow-wrap: anywhere; }
	.inspector-content dd[class^='status-'] { display: flex; align-items: center; gap: 6px; }
	.inspector-content dd[class^='status-'] span { width: 6px; height: 6px; background: currentColor; }
	.inspector-content dd.status-success { color: var(--status-input); }
	.inspector-content dd.status-running { color: var(--status-working); }
	.inspector-content dd.status-error { color: var(--accent-red); }
	.inspector-content dd.status-attention { color: var(--status-permission); }
	.inspect-block { margin-top: var(--space-lg); }
	.inspect-block:first-child { margin-top: 0; }
	.inspect-block summary { cursor: pointer; min-height: 32px; display: flex; align-items: center; list-style: none; }
	.inspect-block summary::-webkit-details-marker { display: none; }
	.inspect-block summary::before {
		content: '›';
		margin-right: var(--space-sm);
		color: var(--text-muted);
	}
	.inspect-block[open] > summary::before { content: '▾'; }
	.inspect-block pre,
	.json-tree {
		max-height: 240px;
		overflow: auto;
		padding: var(--space-md);
		border: 1px solid var(--border-default);
		background: var(--bg-base);
		font-family: var(--font-mono);
		font-size: 11px;
		line-height: 1.5;
		color: var(--text-secondary);
	}
	.inspect-block pre {
		white-space: pre-wrap;
		word-break: break-word;
	}
	.json-row { display: grid; grid-template-columns: minmax(72px, max-content) minmax(0, 1fr); gap: var(--space-sm); align-items: start; }
	.json-key { color: var(--text-muted); overflow-wrap: anywhere; }
	.json-key::after { content: ':'; color: var(--text-muted); }
	.json-string,
	.json-number,
	.json-boolean,
	.json-null,
	.json-empty { min-width: 0; overflow-wrap: anywhere; white-space: pre-wrap; }
	.json-string { color: var(--text-secondary); }
	.json-number { color: var(--text-primary); }
	.json-boolean { color: var(--text-primary); }
	.json-null,
	.json-empty { color: var(--text-muted); }
	.inspect-files { margin-top: var(--space-lg); }
	.inspect-files h4 { margin-bottom: var(--space-sm); }
	.schema-meta { margin-bottom: var(--space-lg); }
	.schema-copy { font-family: var(--font-mono); font-size: 12px; line-height: 1.55; color: var(--text-secondary); }
	.file-list { display: flex; flex-direction: column; gap: 4px; list-style: none; }
	.file-list li { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-family: var(--font-mono); font-size: 12px; color: var(--text-secondary); }
	.inference-note { margin-top: var(--space-sm); font-family: var(--font-mono); font-size: 10px; line-height: 1.45; color: var(--text-muted); }
	.conversation-link {
		width: 100%;
		margin-top: var(--space-xl);
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 2px 8px;
		border: 1px solid var(--border-default);
		background: transparent;
		font-family: var(--font-mono);
		font-size: 10px;
		letter-spacing: 0.08em;
		color: var(--text-muted);
		text-transform: uppercase;
	}
	.conversation-link:hover {
		color: var(--text-primary);
		border-color: var(--text-muted);
	}
	.inspector-empty { display: grid; place-items: center; min-height: 220px; padding: var(--space-xl); text-align: center; }
	.state-msg {
		font-family: var(--font-mono);
		font-size: 13px;
		color: var(--text-muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	@media (max-width: 768px) {
		.event-inspector:not(.docked) {
			--timeline-inspector-peek: 44px;
			position: absolute;
			z-index: 12;
			left: 0;
			right: 0;
			bottom: 0;
			max-height: min(58vh, 460px);
			border-top: 1px solid var(--border-default);
			border-left: 0;
			transform: translateY(calc(100% - var(--timeline-inspector-peek)));
			transition: transform var(--transition-normal);
		}
		.event-inspector:not(.docked).open { transform: translateY(0); }
		.event-inspector:not(.docked) .inspector-heading { min-height: var(--timeline-inspector-peek); padding-left: var(--space-md); padding-right: 0; background: var(--bg-elevated); }
		.event-inspector:not(.docked) .inspector-toggle { display: grid; flex: 0 0 auto; }
		.inspector-tabs { padding-inline: var(--space-md); overflow-x: auto; flex-wrap: nowrap; }
		.inspector-tabs button { height: 44px; }
		.inspect-block summary { min-height: 44px; }
		.event-inspector:not(.docked) .inspector-body { max-height: calc(min(58vh, 460px) - var(--timeline-inspector-peek) - 44px); padding-bottom: env(safe-area-inset-bottom); }
	}

	@media (max-width: 480px) {
		.inspector-content { padding: var(--space-md); }
	}

	@media (pointer: coarse) {
		.inspector-toggle,
		.inspector-tabs button { min-height: 44px; }
	}

	@media (prefers-reduced-motion: reduce) {
		.event-inspector,
		.inspector-toggle span { animation: none; transition: none; }
	}
</style>
