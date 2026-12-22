<script lang="ts">
	import { untrack } from 'svelte';
	import type { Message } from '$lib/types';
	import type { ToolCallFacts } from '$lib/activity-utils';
	import { TOOL_FAILED_LABEL } from '$lib/activity-utils';
	import { phraseMatch } from '$lib/text-search';
	import { formatMessageTime } from '$lib/time-utils';
	import Icon from '$lib/components/ui/Icon.svelte';
	import {
		describeLoneResult,
		describeToolCall,
		parseToolResult,
		parseToolUse,
		toolRunSummary,
		type ToolRun,
		type ToolSection
	} from '$lib/tool-calls';

	interface Props {
		/** A tool use row, or a result with no call to fold into. */
		message: Message;
		/** The result folded into this call. */
		result?: Message | null;
		/** What the activity records about this call. */
		facts?: ToolCallFacts | null;
		projectPath?: string | null;
		/** The run this row starts, for its header. */
		run?: ToolRun | null;
		/** This row ends its run. */
		last?: boolean;
		/** Start open (the REVIEW tab's change panel). Default: only a failed call. */
		open?: boolean;
		/** Words being looked for in this call: it opens and shows where they are. */
		find?: { phrase: string } | null;
	}

	let { message, result = null, facts = null, projectPath = null, run = null, last = false, open = false, find = null }: Props = $props();

	/** Lines of an output shown before "Show all". */
	const PREVIEW_LINES = 12;

	let callId = $derived(message.messageType === 'ToolUse' ? parseToolUse(message).id : null);

	let view = $derived.by(() => {
		if (message.messageType === 'ToolUse') {
			return describeToolCall(parseToolUse(message), result ? parseToolResult(result) : null, facts, projectPath);
		}
		return describeLoneResult(parseToolResult(message));
	});

	let userToggled = $state<boolean | null>(null);
	let expanded = $derived(userToggled ?? (open || view.failed));
	let showRaw = $state(false);
	let fullOutputs = $state<Record<number, boolean>>({});
	let expandable = $derived(view.sections.length > 0 || !!message.content);
	let time = $derived(formatMessageTime(result?.timestamp ?? message.timestamp));

	function toggle() {
		if (expandable) userToggled = !expanded;
	}

	function outputLines(section: Extract<ToolSection, { kind: 'output' }>, index: number) {
		const lines = section.text.replace(/\n+$/, '').split('\n');
		if (fullOutputs[index] || lines.length <= PREVIEW_LINES) return { text: lines.join('\n'), hidden: 0, total: lines.length };
		const shown = section.tail ? lines.slice(-PREVIEW_LINES) : lines.slice(0, PREVIEW_LINES);
		return { text: shown.join('\n'), hidden: lines.length - PREVIEW_LINES, total: lines.length };
	}

	function sectionText(section: ToolSection): string {
		switch (section.kind) {
			case 'diff': return section.lines.map((line) => line.text).join('\n');
			case 'todo': return section.items.map((item) => item.text).join('\n');
			case 'fields': return section.rows.flat().join('\n');
			default: return section.text;
		}
	}

	$effect(() => {
		const words = find?.phrase;
		if (!words) return;
		untrack(() => {
			// The messages moved (the tool rows were loaded): not this call any more.
			if (!phraseMatch(rawText, words)) return;
			userToggled = true;
			let shown = [view.label, view.arg, view.note].some((text) => phraseMatch(text ?? '', words));
			view.sections.forEach((section, index) => {
				if (!phraseMatch(sectionText(section), words)) return;
				shown = true;
				if (section.kind === 'output' && !phraseMatch(outputLines(section, index).text, words)) {
					fullOutputs = { ...fullOutputs, [index]: true };
				}
			});
			// Only in the record: a field the row does not show.
			if (!shown) showRaw = true;
		});
	});

	let rawText = $derived(
		result ? `${message.content}\n\n${result.content}` : message.content
	);
</script>

<div class="tool-slot" class:run-start={!!run} class:run-end={last} data-tool-call={callId ?? undefined}>
	{#if run}
		<div class="tool-run-head">
			<span class="run-icon">⚙</span>
			<span class="run-title">Tools</span>
			<span class="run-sum">
				{toolRunSummary(run).join(' · ')}{#if run.failed}{' · '}<span class="run-failed">{run.failed} {TOOL_FAILED_LABEL}</span>{/if}
			</span>
			<span class="run-time">
				{formatMessageTime(run.firstTimestamp)}{#if formatMessageTime(run.lastTimestamp) !== formatMessageTime(run.firstTimestamp)}{' – '}{formatMessageTime(run.lastTimestamp)}{/if}
			</span>
		</div>
	{/if}

	<button
		type="button"
		class="tool-row"
		class:failed={view.failed}
		class:lone={message.messageType !== 'ToolUse'}
		aria-expanded={expandable ? expanded : undefined}
		disabled={!expandable}
		onclick={toggle}
	>
		<span class="chevron-mark" class:closed={!expanded}>
			{#if expandable}<Icon name="chevron" size={10} />{/if}
		</span>
		<span class="tool">{view.label}</span>
		<span class="arg" title={view.arg}>{view.arg}</span>
		<span class="note" title={view.note}>{view.note}</span>
		<span class="facts">
			{#if view.added || view.removed}
				{#if view.added}<span class="add">+{view.added}</span>{/if}{#if view.added && view.removed}{' '}{/if}{#if view.removed}<span class="del">−{view.removed}</span>{/if}{#if view.facts.length || view.failed}{' · '}{/if}
			{/if}
			{view.facts.join(' · ')}{#if view.failed}{view.facts.length ? ' · ' : ''}<span class="failed-label">{TOOL_FAILED_LABEL}</span>{/if}
		</span>
		<span class="time">{time}</span>
	</button>

	{#if expanded && expandable}
		<div class="tool-body">
			{#each view.sections as section, index}
				{#if section.kind === 'command'}
					<pre class="command"><span class="prompt">$</span> {section.text}</pre>
				{:else if section.kind === 'output'}
					{@const out = outputLines(section, index)}
					<div class="caption">
						<span>{section.label}{#if out.hidden} · {section.tail ? 'last' : 'first'} {PREVIEW_LINES} of {out.total} lines{/if}</span>
						{#if out.hidden || fullOutputs[index]}
							<button type="button" class="link" onclick={() => (fullOutputs = { ...fullOutputs, [index]: !fullOutputs[index] })}>
								{fullOutputs[index] ? 'Show less' : 'Show all'}
							</button>
						{/if}
					</div>
					<pre class="output" class:error={section.error}>{out.text}</pre>
				{:else if section.kind === 'diff'}
					<pre class="diff">{#each section.lines as line}<span class="d {line.kind}"><span class="sign">{line.kind === 'add' ? '+' : line.kind === 'del' ? '-' : ' '}</span>{line.text}</span>{/each}</pre>
				{:else if section.kind === 'todo'}
					<ul class="todo">
						{#each section.items as item}
							<li class={item.status}>
								<span class="mark">{item.status === 'done' ? '✓' : item.status === 'active' ? '◐' : '○'}</span>
								<span class="text">{item.text}</span>
							</li>
						{/each}
					</ul>
				{:else if section.kind === 'fields'}
					<dl class="fields">
						{#each section.rows as [key, value]}
							<dt>{key}</dt>
							<dd>{value}</dd>
						{/each}
					</dl>
				{:else if section.kind === 'text'}
					<div class="caption"><span>{section.label}</span></div>
					<pre class="output">{section.text}</pre>
				{/if}
			{/each}
			<div class="raw-bar">
				<button type="button" class="link" onclick={() => (showRaw = !showRaw)}>{showRaw ? 'Hide raw' : 'Raw'}</button>
			</div>
			{#if showRaw}
				<pre class="output raw">{rawText}</pre>
			{/if}
		</div>
	{/if}
</div>

<style>
	.tool-slot {
		/* Holds its children's margins, so the run reads as one block. */
		display: flow-root;
		padding: 0 var(--space-lg);
		border-left: 1px solid var(--status-input);
		background: rgba(0, 255, 136, 0.015);
	}

	.tool-slot.run-start {
		margin-top: var(--space-sm);
		padding-top: var(--space-md);
	}

	.tool-slot.run-end {
		margin-bottom: var(--space-sm);
		padding-bottom: var(--space-md);
	}

	.tool-run-head {
		display: flex;
		align-items: baseline;
		gap: var(--space-sm);
		margin-bottom: var(--space-sm);
		font-family: var(--font-mono);
		font-size: 12px;
	}

	.run-icon {
		color: var(--text-muted);
	}

	.run-title {
		color: var(--status-input);
		font-weight: 500;
		text-transform: uppercase;
		letter-spacing: 0.1em;
	}

	.run-sum {
		color: var(--text-muted);
		letter-spacing: 0.05em;
	}

	.run-failed {
		color: var(--accent-red);
	}

	.run-time {
		margin-left: auto;
		color: var(--text-muted);
		letter-spacing: 0.05em;
		white-space: nowrap;
	}

	.tool-row {
		display: grid;
		grid-template-columns: 12px minmax(56px, max-content) minmax(0, max-content) minmax(0, 1fr) auto auto;
		align-items: baseline;
		column-gap: var(--space-md);
		width: 100%;
		padding: 5px var(--space-sm);
		margin: 0;
		border: none;
		background: none;
		color: inherit;
		font-family: var(--font-mono);
		font-size: 13px;
		text-align: left;
		cursor: pointer;
	}

	.tool-row:disabled {
		cursor: default;
	}

	.tool-row:hover:not(:disabled) {
		background: rgba(255, 255, 255, 0.03);
	}

	.tool-row:focus-visible {
		outline: 1px solid var(--border-focus);
		outline-offset: -1px;
	}

	.tool {
		color: var(--text-secondary);
		white-space: nowrap;
	}

	.tool-row.failed .tool,
	.failed-label {
		color: var(--accent-red);
	}

	.arg {
		color: var(--text-primary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.tool-row.lone .arg {
		color: var(--text-secondary);
	}

	.note {
		min-width: 0;
		color: var(--text-muted);
		font-family: var(--font-sans);
		font-size: 13px;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	.facts,
	.time {
		color: var(--text-muted);
		font-size: 12px;
		white-space: nowrap;
		text-align: right;
		letter-spacing: 0.05em;
	}

	.add {
		color: var(--status-input);
	}

	.del {
		color: var(--accent-red);
	}

	.tool-body {
		margin: 2px 0 var(--space-sm) calc(12px + var(--space-md) + var(--space-sm));
		border: 1px solid var(--border-muted);
		background: var(--bg-elevated);
		font-family: var(--font-mono);
		font-size: 12px;
		line-height: 1.6;
		color: var(--text-description);
		overflow: hidden;
	}

	.tool-body pre {
		margin: 0;
		padding: var(--space-sm) var(--space-md);
		font: inherit;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}

	.tool-body > * + * {
		border-top: 1px solid var(--border-muted);
	}

	.tool-body > .caption + pre {
		border-top: none;
	}

	.command {
		color: var(--text-primary);
	}

	.prompt {
		color: var(--status-input);
	}

	.output {
		max-height: 480px;
		overflow-y: auto;
	}

	.output.error {
		color: #ff8a8a;
	}

	.caption {
		display: flex;
		gap: var(--space-md);
		padding: 4px var(--space-md);
		color: var(--text-muted);
		font-size: 11px;
		letter-spacing: 0.05em;
		text-transform: uppercase;
	}

	.link {
		margin-left: auto;
		padding: 0;
		border: none;
		background: none;
		color: var(--text-secondary);
		font: inherit;
		text-transform: none;
		cursor: pointer;
	}

	.link:hover {
		color: var(--text-primary);
	}

	.diff {
		max-height: 480px;
		overflow-y: auto;
		padding: var(--space-sm) 0 !important;
	}

	.d {
		display: block;
		min-height: 1.6em;
		padding: 0 var(--space-md);
	}

	.sign {
		display: inline-block;
		width: 1.5ch;
		color: var(--text-muted);
	}

	.d.add {
		background: rgba(0, 255, 136, 0.07);
		color: #8af5c0;
	}

	.d.del {
		background: rgba(255, 68, 68, 0.08);
		color: #ff9a9a;
	}

	.d.file {
		color: var(--text-muted);
	}

	.d.file .sign {
		display: none;
	}

	.todo {
		margin: 0;
		padding: var(--space-sm) var(--space-md);
		list-style: none;
	}

	.todo li {
		display: flex;
		gap: var(--space-sm);
	}

	.todo .done .mark {
		color: var(--status-input);
	}

	.todo .done .text {
		color: var(--text-muted);
		text-decoration: line-through;
	}

	.todo .active .mark {
		color: var(--status-permission);
	}

	.todo .active .text {
		color: var(--text-primary);
	}

	.fields {
		display: grid;
		grid-template-columns: max-content minmax(0, 1fr);
		gap: 2px var(--space-md);
		margin: 0;
		padding: var(--space-sm) var(--space-md);
	}

	.fields dt {
		color: var(--text-muted);
	}

	.fields dd {
		margin: 0;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		max-height: 12em;
		overflow-y: auto;
	}

	.raw-bar {
		display: flex;
		padding: 2px var(--space-md);
		font-size: 11px;
	}

	.raw {
		color: var(--text-muted);
	}
</style>
