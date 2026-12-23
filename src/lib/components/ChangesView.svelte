<script lang="ts">
	// REVIEW tab › Changes: what the session changed, file by file.
	// "Whole session" is git's diff between the commit before the session
	// (or the one the person picks) and the working tree; "Each edit" is one
	// recorded edit of the file, from the conversation. Flags sit under the
	// lines their edit changed. "Open in …" and "Diff in …" hand the file to
	// the person's own editor and diff tool (Settings › Review).
	import { untrack } from 'svelte';
	import type { Conversation, DiffHunk, FileChange, Message, ReviewFlag, SessionActivity, SessionChanges, SessionReview } from '$lib/types';
	import { getSessionChanges, openDiffTool, openInEditor, getGitDiffTool } from '$lib/api';
	import { diffAll, splitRows, toHunks } from '$lib/diff-hunks';
	import { parseToolUse, pairToolCalls } from '$lib/tool-calls';
	import { bySubagent } from '$lib/review-text';
	import {
		reviewToolPreferences,
		saveReviewToolPreferences,
		editorChoice,
		diffToolChoice,
		editorName,
		diffToolName
	} from '$lib/stores/review-tools';
	import Select from './ui/Select.svelte';
	import ToolCallRow from './ToolCallRow.svelte';

	interface Props {
		review: SessionReview;
		activity: SessionActivity | null;
		conversation: Conversation | null;
		/** Absolute (or recorded) path of the file to show first. */
		initialPath?: string | null;
		/** Show this recorded edit (activity `seq`) first, as "Each edit". */
		initialSeq?: number | null;
		/** Open in this scope (back from the timeline). */
		initialScope?: 'session' | 'edit' | null;
		/** The live session's process, for "Auto" (the editor it runs in). */
		pid?: number | null;
		onBack: () => void;
		onTimeline: (seq: number) => void;
	}

	let { review, activity, conversation, initialPath = null, initialSeq = null, initialScope = null, pid = null, onBack, onTimeline }: Props = $props();

	let changes = $state.raw<SessionChanges | null>(null);
	let loading = $state(true);
	let loadError = $state<string | null>(null);
	let base = $state<string | null>(null);
	let selectedKey = $state<string | null>(null);
	let scope = $state<'session' | 'edit'>('session');
	let editIndex = $state(0);
	let notice = $state<{ text: string; bad: boolean } | null>(null);
	let gitTool = $state<string | null>(null);

	// ── Data ─────────────────────────────────────────────────────────

	let request = 0;
	async function load(commit: string | null) {
		const mine = ++request;
		const { sessionId, provider } = review;
		loading = true;
		loadError = null;
		try {
			const read = await getSessionChanges(sessionId, provider, commit);
			if (mine !== request) return;
			changes = read;
			if (!read) loadError = 'Changes are not available here.';
		} catch (error) {
			if (mine === request) loadError = error instanceof Error ? error.message : String(error);
		} finally {
			if (mine === request) loading = false;
		}
	}

	// The queue refresh hands in a new card object for the same session:
	// only another session reloads (and drops the picked base).
	const sessionKey = $derived(review.sessionKey);
	$effect(() => {
		void sessionKey;
		untrack(() => {
			base = null;
			void load(null);
		});
	});

	$effect(() => {
		const root = changes?.repoRoot;
		if ($reviewToolPreferences.diffTool !== 'git') return;
		void getGitDiffTool(root ?? null).then((tool) => (gitTool = tool)).catch(() => (gitTool = null));
	});

	function pickBase(commit: string) {
		base = commit;
		void load(commit);
	}

	// ── Files ────────────────────────────────────────────────────────

	interface EditRef {
		seq: number;
		timestamp: string;
		callId?: string;
		flags: string[];
	}

	interface Item {
		key: string;
		/** As shown: relative to the repository, or `~/…`. */
		path: string;
		absolutePath: string;
		recorded: boolean;
		/** Only a subagent edited it, as the card has it: `edits` is empty. */
		subagent?: string;
		outside: boolean;
		change: FileChange | null;
		edits: EditRef[];
		/** What the card flags about the whole file. */
		flags: string[];
	}

	function sameFile(recorded: string, absolute: string, relative: string): boolean {
		return recorded === absolute || (!recorded.startsWith('/') && !recorded.startsWith('~') && (recorded === relative || recorded.replace(/^\.\//, '') === relative));
	}

	/** What a flag says of a file that was edited after its run. */
	function editedAfterLabel(flag: ReviewFlag): string {
		return flag.kind === 'editedAfterPass' ? 'Edited after the last passing test run' : 'Edited after the failing run';
	}

	function flagsOnEdit(edit: { seq: number; timestamp: string }, displayPath: string): string[] {
		const out: string[] = [];
		for (const flag of review.flags) {
			if (flag.seq === edit.seq && flag.kind === 'testsChanged') out.push(flag.title);
			// One flag lists every sensitive file of its rule.
			else if (flag.kind === 'secretAccess' && flag.paths?.includes(displayPath)) out.push(flag.title);
			else if (
				['editedAfterPass', 'claimedSuccess', 'endedOnFailure'].includes(flag.kind) &&
				(flag.editedAfter ?? []).some((p) => p === displayPath || displayPath.endsWith(`/${p}`) || p.endsWith(`/${displayPath}`)) &&
				edit.timestamp > flag.timestamp
			) {
				out.push(editedAfterLabel(flag));
			}
		}
		return out;
	}

	let items = $derived.by((): Item[] => {
		const list: Item[] = [];
		const edits = (activity?.events ?? []).filter((e) => e.kind === 'fileEdit');
		const editsOf = (absolute: string, relative: string, display: string): EditRef[] =>
			edits
				.filter((e) => e.kind === 'fileEdit' && sameFile(e.path, absolute, relative))
				.map((e) => ({ seq: e.seq, timestamp: e.timestamp, callId: e.callId, flags: flagsOnEdit(e, display) }));
		const fileFlags = (display: string, subagent?: string): string[] => {
			const labels = review.flags.flatMap((f) => {
				if (['unrecordedChanges', 'testsChanged'].includes(f.kind) && (f.paths ?? (f.path ? [f.path] : [])).includes(display)) return [f.title];
				// This timeline has no edit of a subagent to put it on.
				return subagent && f.editedAfter?.includes(display) ? [editedAfterLabel(f)] : [];
			});
			return [...new Set(labels)];
		};
		const seen = new Set<string>();
		for (const change of changes?.files ?? []) {
			const recordedFile = review.files.items.find((f) => sameFile(f.path, change.absolutePath, change.path));
			const display = recordedFile?.displayPath ?? change.path;
			seen.add(change.absolutePath);
			if (recordedFile) seen.add(recordedFile.path);
			list.push({
				key: change.absolutePath,
				path: change.path,
				absolutePath: change.absolutePath,
				recorded: change.recorded === true || recordedFile !== undefined,
				subagent: recordedFile?.subagent,
				outside: false,
				change,
				edits: editsOf(change.absolutePath, change.path, display),
				flags: fileFlags(display, recordedFile?.subagent)
			});
		}
		// Recorded files git does not show: outside the repository, or
		// changed back since.
		for (const file of review.files.items) {
			if (seen.has(file.path)) continue;
			const outside = file.outsideProject === true || (changes?.repoRoot ? !file.path.startsWith(changes.repoRoot) : true);
			list.push({
				key: file.path,
				path: file.displayPath,
				absolutePath: file.path,
				recorded: true,
				subagent: file.subagent,
				outside,
				change: null,
				edits: editsOf(file.path, file.displayPath, file.displayPath),
				flags: fileFlags(file.displayPath, file.subagent)
			});
		}
		const rank = (item: Item) => (item.outside ? 2 : item.recorded ? 0 : 1);
		return list.sort((a, b) => rank(a) - rank(b));
	});

	let agentItems = $derived(items.filter((i) => i.recorded && !i.outside));
	let otherItems = $derived(items.filter((i) => !i.recorded));
	let outsideItems = $derived(items.filter((i) => i.outside));
	let selected = $derived(items.find((i) => i.key === selectedKey) ?? items[0] ?? null);
	let edit = $derived(selected?.edits[Math.min(editIndex, Math.max(0, (selected?.edits.length ?? 1) - 1))] ?? null);

	// The first file, edit and scope: from what the person clicked.
	let placed = $state(false);
	$effect(() => {
		if (placed || loading) return;
		placed = true;
		const target = initialPath ? items.find((i) => i.absolutePath === initialPath || i.path === initialPath || i.key === initialPath) : null;
		const bySeq = initialSeq !== null ? items.find((i) => i.edits.some((e) => e.seq === initialSeq)) : null;
		const item = target ?? bySeq ?? items[0] ?? null;
		selectedKey = item?.key ?? null;
		if (item && initialSeq !== null) {
			const index = item.edits.findIndex((e) => e.seq === initialSeq);
			if (index >= 0) {
				editIndex = index;
				// A flag on an edit opens that edit; a file opens the whole session.
				scope = item.edits[index].flags.length > 0 && !initialPath ? 'edit' : 'session';
			}
		}
		// A file git has no diff for (outside the repository) shows its edits.
		if (item && !item.change && item.edits.length > 0) scope = 'edit';
		else if (initialScope) scope = initialScope;
	});

	/** Where the person is, to come back to it from the timeline. */
	export function position(): { path: string | null; seq: number | null; scope: 'session' | 'edit' } {
		return { path: selected?.key ?? null, seq: scope === 'edit' ? (edit?.seq ?? null) : null, scope };
	}

	function selectItem(item: Item) {
		selectedKey = item.key;
		editIndex = 0;
		if (!item.change && item.edits.length > 0) scope = 'edit';
		notice = null;
	}

	export function moveFile(delta: number) {
		if (items.length === 0) return;
		const index = items.findIndex((i) => i.key === selected?.key);
		const next = items[Math.min(items.length - 1, Math.max(0, index + delta))];
		if (next) {
			selectItem(next);
			document.querySelector(`[data-change-key="${CSS.escape(next.key)}"]`)?.scrollIntoView({ block: 'nearest' });
		}
	}

	export function moveEdit(delta: number) {
		if (!selected || selected.edits.length === 0) return;
		if (scope !== 'edit') {
			scope = 'edit';
			editIndex = delta > 0 ? 0 : selected.edits.length - 1;
			return;
		}
		editIndex = Math.min(selected.edits.length - 1, Math.max(0, editIndex + delta));
	}

	export function toggleScope() {
		if (scope === 'edit' && selected?.change) scope = 'session';
		else if (selected && selected.edits.length > 0) scope = 'edit';
	}

	// ── The edit, from the conversation ──────────────────────────────

	let pairing = $derived(pairToolCalls(conversation?.messages));
	let editCall = $derived.by((): { message: Message; result: Message | null; old: string | null; new: string | null; tool: string } | null => {
		const id = edit?.callId;
		const messages = conversation?.messages;
		if (!id || !messages) return null;
		const index = messages.findIndex((m) => m.messageType === 'ToolUse' && parseToolUse(m).id === id);
		if (index < 0) return null;
		const parsed = parseToolUse(messages[index]);
		const input = (parsed.input && typeof parsed.input === 'object' ? parsed.input : {}) as Record<string, unknown>;
		const text = (key: string) => (typeof input[key] === 'string' ? (input[key] as string) : null);
		const resultIndex = pairing.resultFor.get(index);
		return {
			message: messages[index],
			result: resultIndex === undefined ? null : messages[resultIndex],
			tool: parsed.tool,
			old: text('old_string') ?? text('oldString') ?? (text('content') !== null ? '' : null),
			new: text('new_string') ?? text('newString') ?? text('content')
		};
	});

	/** The line of the working tree file where `text` starts, from the diff. */
	function locate(change: FileChange | null, text: string | null): number | null {
		if (!change || !text) return null;
		const first = text.split('\n').find((line) => line.trim().length > 0)?.trim();
		if (!first) return null;
		for (const hunk of change.hunks) {
			for (const line of hunk.lines) if (line.kind !== 'del' && line.new !== undefined && line.text.trim() === first) return line.new;
		}
		return null;
	}

	let editLine = $derived(locate(selected?.change ?? null, editCall?.new ?? null));
	let editHunks = $derived.by((): DiffHunk[] => {
		if (!editCall || editCall.old === null || editCall.new === null) return [];
		const offset = editLine !== null ? editLine - 1 : 0;
		return toHunks(diffAll(editCall.old, editCall.new), 3, offset, offset);
	});

	// Flags under the hunk their edit changed (whole session view).
	let notesByHunk = $derived.by(() => {
		const notes = new Map<number, string[]>();
		const loose: string[] = [];
		if (!selected) return { notes, loose };
		for (const ref of selected.edits) {
			if (ref.flags.length === 0) continue;
			const call = conversation?.messages.find((m) => m.messageType === 'ToolUse' && parseToolUse(m).id === ref.callId);
			const input = call ? (parseToolUse(call).input as Record<string, unknown> | null) : null;
			const text = input && typeof input === 'object' ? ((input.new_string ?? input.content) as string | undefined) : undefined;
			const line = locate(selected.change, text ?? null);
			const index = line === null ? -1 : (selected.change?.hunks.findIndex((h) => line >= h.newStart && line < h.newStart + Math.max(1, h.newLines)) ?? -1);
			const label = `▲ Edit ${selected.edits.indexOf(ref) + 1} (${clock(ref.timestamp)}): ${ref.flags.join('; ')}`;
			if (index >= 0) notes.set(index, [...(notes.get(index) ?? []), label]);
			else loose.push(label);
		}
		return { notes, loose };
	});

	// ── Text ─────────────────────────────────────────────────────────

	function clock(timestamp: string | undefined): string {
		if (!timestamp) return '';
		const date = new Date(timestamp);
		return isNaN(date.getTime()) ? '' : date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
	}

	function day(timestamp: string | undefined): string {
		if (!timestamp) return '';
		const date = new Date(timestamp);
		return isNaN(date.getTime()) ? '' : date.toLocaleString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
	}

	function sourceText(source: string | undefined): string {
		switch (source) {
			case 'recorded': return 'HEAD when the session started';
			case 'beforeStart': return 'last commit before the session';
			case 'chosen': return 'picked by you';
			case 'head': return 'HEAD';
			case 'empty': return 'empty repository';
			default: return '';
		}
	}

	let firstLine = $derived.by(() => {
		if (scope === 'edit' && editLine !== null) {
			// The first line the edit added, not the context before it.
			for (const hunk of editHunks) for (const line of hunk.lines) if (line.kind === 'add' && line.new !== undefined) return line.new;
			return editLine;
		}
		for (const hunk of selected?.change?.hunks ?? []) for (const line of hunk.lines) if (line.kind === 'add' && line.new !== undefined) return line.new;
		return selected?.change?.hunks[0]?.newStart ?? null;
	});

	// ── Opening in the person's tools ────────────────────────────────

	let editorLabel = $derived(editorName($reviewToolPreferences));
	let toolLabel = $derived(diffToolName($reviewToolPreferences, gitTool));

	export async function openEditor() {
		if (!selected) return;
		notice = null;
		try {
			const used = await openInEditor(selected.absolutePath, firstLine, editorChoice($reviewToolPreferences), pid);
			notice = used === null ? { text: 'Opening files is available in the desktop app.', bad: true } : { text: `Opened ${selected.path}${firstLine ? `:${firstLine}` : ''} in ${used}.`, bad: false };
		} catch (error) {
			notice = { text: error instanceof Error ? error.message : String(error), bad: true };
		}
	}

	async function diff(paths: string[]) {
		if (!changes?.repoRoot || !changes.base) return;
		notice = null;
		try {
			const used = await openDiffTool(changes.repoRoot, changes.base.commit, paths, diffToolChoice($reviewToolPreferences));
			notice = used === null
				? { text: 'Diff tools open from the desktop app.', bad: true }
				: { text: `Opened ${paths.length === 1 ? paths[0] : `${paths.length} files`} in ${used === 'custom command' ? toolLabel : used}.`, bad: false };
		} catch (error) {
			notice = { text: error instanceof Error ? error.message : String(error), bad: true };
		}
	}

	export function diffFile() {
		if (selected?.change) void diff([selected.change.path]);
	}

	function diffAllFiles() {
		void diff((changes?.files ?? []).filter((f) => !f.binary).map((f) => f.path));
	}

	let fileOptions = $derived(items.map((i) => ({ value: i.key, label: `${i.edits.some((e) => e.flags.length) || i.flags.length ? '▲ ' : ''}${i.path}` })));
</script>

{#snippet fileRow(item: Item)}
	{@const flagged = item.flags.length > 0 || item.edits.some((e) => e.flags.length > 0)}
	<button type="button" class="file" class:sel={selected?.key === item.key} data-change-key={item.key} onclick={() => selectItem(item)} title={item.absolutePath}>
		<span class="p" class:fl={flagged}>{flagged ? '▲ ' : ''}{item.path}</span>
		<span class="n">
			{#if item.change?.binary}<span class="x">binary</span>
			{:else if item.change?.status === 'deleted'}<span class="del">deleted</span>
			{:else if item.change?.status === 'added'}<span class="add">new +{item.change.added}</span>
			{:else if item.change}<span class="add">+{item.change.added}</span> <span class="del">−{item.change.removed}</span>
			{:else if item.outside}<span class="x">record only</span>
			{:else}<span class="x">no change left</span>{/if}
		</span>
	</button>
{/snippet}

{#snippet unified(hunks: DiffHunk[], notes: Map<number, string[]> | null, single: boolean)}
	{#each hunks as hunk, index (index)}
		<div class="hunk-head">@@ −{hunk.oldStart},{hunk.oldLines} +{hunk.newStart},{hunk.newLines} @@{#if hunk.section}<span>{hunk.section}</span>{/if}</div>
		{#if $reviewToolPreferences.diffLayout === 'split' && !single && selected?.change?.status === 'modified'}
			{#each splitRows(hunk) as row, r (r)}
				<div class="ln split">
					<i>{row.left?.old ?? ''}</i><span class={row.left ? row.left.kind : 'none'}>{row.left ? (row.left.kind === 'del' ? '−' : ' ') : ''} {row.left?.text ?? ''}</span>
					<i>{row.right?.new ?? ''}</i><span class={row.right ? row.right.kind : 'none'}>{row.right ? (row.right.kind === 'add' ? '+' : ' ') : ''} {row.right?.text ?? ''}</span>
				</div>
			{/each}
		{:else}
			{#each hunk.lines as line, l (l)}
				<div class={`ln ${line.kind}`} class:single>
					{#if !single}<i>{line.old ?? ''}</i>{/if}<i>{line.new ?? ''}</i><span>{line.kind === 'add' ? '+' : line.kind === 'del' ? '−' : ' '} {line.text}</span>
				</div>
			{/each}
		{/if}
		{#each notes?.get(index) ?? [] as note (note)}
			<div class="note">{note}</div>
		{/each}
	{/each}
{/snippet}

<section class="changes" aria-label="Changes">
	<header class="head">
		<button type="button" class="btn" onclick={onBack} title="Back to the card (Esc)">← Review card</button>
		<span class="title">{review.title ?? review.sessionId} · changes</span>
		<span class="sp"></span>
		{#if changes?.repoRoot && (changes.files.length ?? 0) > 0}
			<button type="button" class="btn" onclick={diffAllFiles} title="Every file of the diff in your diff tool (Settings › Review)">Open all<span class="wide">&nbsp;in {toolLabel}</span></button>
		{/if}
	</header>

	{#if loading && !changes}
		<div class="note-line">Reading the changes…</div>
	{:else if loadError}
		<div class="note-line bad" role="alert">{loadError}</div>
	{:else}
		<div class="body">
			<aside class="files" aria-label="Files">
				<div class="scope" role="group" aria-label="Show">
					<button type="button" class:on={scope === 'session'} aria-pressed={scope === 'session'} disabled={!selected?.change} onclick={() => (scope = 'session')}>Whole session</button>
					<button type="button" class:on={scope === 'edit'} aria-pressed={scope === 'edit'} disabled={!selected || selected.edits.length === 0} onclick={() => (scope = 'edit')}>Each edit</button>
				</div>
				<div class="pick-file">
					<Select options={fileOptions} value={selected?.key ?? ''} ariaLabel="File" onchange={(key) => { const item = items.find((i) => i.key === key); if (item) selectItem(item); }} />
				</div>
				<div class="lists">
					{#if agentItems.length > 0}
						<div class="sh">Edited by the agent · {agentItems.length}{outsideItems.length > 0 ? ` + ${outsideItems.length} outside` : ''}</div>
						{#each agentItems as item (item.key)}{@render fileRow(item)}{/each}
					{/if}
					{#if otherItems.length > 0}
						<div class="sh">Also changed · not in the record</div>
						{#each otherItems as item (item.key)}{@render fileRow(item)}{/each}
					{/if}
					{#if outsideItems.length > 0}
						<div class="sh">Outside the repository</div>
						{#each outsideItems as item (item.key)}{@render fileRow(item)}{/each}
					{/if}
					{#if items.length === 0}
						<div class="note-line">{changes?.note ?? 'No file changed.'}</div>
					{/if}
					{#if changes?.truncated}<div class="note-line">More files changed than are listed.</div>{/if}
				</div>
				{#if changes?.base}
					<div class="base" class:has-pick={(changes.baseChoices?.length ?? 0) > 0}>
						<div class="sh">Compared with</div>
						<div class="base-line" title={changes.base.commit}><b>{changes.base.short}</b> {changes.base.subject ?? ''}</div>
						<div class="base-src">{sourceText(changes.base.source)}{changes.base.committedAt ? ` · ${day(changes.base.committedAt)}` : ''}</div>
						{#if (changes.baseChoices?.length ?? 0) > 0}
							<Select
								options={changes.baseChoices!.map((c) => ({ value: c.commit, label: `${c.short} · ${c.subject}`.slice(0, 64) }))}
								value={base ?? changes.base.commit}
								ariaLabel="Compare with another commit"
								onchange={pickBase}
							/>
						{/if}
					</div>
				{:else if changes?.note}
					<div class="base"><div class="note-line">{changes.note}</div></div>
				{/if}
			</aside>

			<div class="diff">
				{#if selected}
					<div class="bar">
						<b class="path" title={selected.path}><bdi>{selected.path}</bdi></b>
						{#if selected.edits.length > 0}<span class="chip" title="Edits the agent made to this file">{selected.edits.length} edit{selected.edits.length === 1 ? '' : 's'}</span>
						{:else if selected.subagent}<span class="chip" title={`${bySubagent(selected)}\nIts edits are in its own conversation.`}>subagent</span>{/if}
						{#if selected.change?.dirtyBefore}<span class="chip warn" title="It had uncommitted changes when the session started: some lines may be yours.">changed before the session</span>{/if}
						<span class="sp"></span>
						{#if scope === 'session' && selected.change?.status === 'modified'}
							<div class="layout" role="group" aria-label="Layout">
								<button type="button" class:on={$reviewToolPreferences.diffLayout === 'unified'} aria-pressed={$reviewToolPreferences.diffLayout === 'unified'} onclick={() => saveReviewToolPreferences({ diffLayout: 'unified' })}>Unified</button>
								<button type="button" class:on={$reviewToolPreferences.diffLayout === 'split'} aria-pressed={$reviewToolPreferences.diffLayout === 'split'} onclick={() => saveReviewToolPreferences({ diffLayout: 'split' })}>Split</button>
							</div>
						{/if}
						{#if selected.change?.status !== 'deleted'}
							<button type="button" class="btn" onclick={openEditor} title="Open the file at this line (o)">Open in {editorLabel}{firstLine ? ` :${firstLine}` : ''}</button>
						{/if}
						{#if selected.change && changes?.base}
							<button type="button" class="btn" onclick={diffFile} title="This file's diff in your diff tool (d)">Diff in {toolLabel}</button>
						{/if}
					</div>
					{#if selected.edits.length > 0}
						<div class="steps" role="group" aria-label="Edits of this file">
							<span class="k">Edits:</span>
							{#each selected.edits as ref, i (ref.seq)}
								<button
									type="button"
									class:cur={scope === 'edit' && edit?.seq === ref.seq}
									class:flag={ref.flags.length > 0}
									title={ref.flags.join('\n') || `Edit ${i + 1}`}
									onclick={() => { editIndex = i; scope = 'edit'; }}
								>{clock(ref.timestamp)} #{i + 1}{ref.flags.length > 0 ? ' ▲' : ''}</button>
							{/each}
							<span class="k hint">← → step</span>
						</div>
					{/if}
					{#if notice}<div class="notice" class:bad={notice.bad} role="status">{notice.text}</div>{/if}
					{#if selected.flags.length > 0}
						{#each selected.flags as flag (flag)}
							<div class="note top">▲ {flag}</div>
						{/each}
					{/if}

					<div class="lines">
						{#if scope === 'edit' && edit}
							<div class="edit-head">
								Edit {selected.edits.indexOf(edit) + 1} of {selected.edits.length} · {clock(edit.timestamp)}
								{#if editLine === null && editHunks.length > 0}<span class="x"> · line numbers count from the edit (the text is no longer in the file)</span>{/if}
								<button type="button" class="link" onclick={() => onTimeline(edit.seq)}>show in timeline</button>
							</div>
							{#each edit.flags as flag (flag)}<div class="note">▲ {flag}</div>{/each}
							{#if editHunks.length > 0}
								{@render unified(editHunks, null, true)}
							{:else if editCall}
								{#key editCall.message}<ToolCallRow message={editCall.message} result={editCall.result} projectPath={review.projectPath ?? null} open />{/key}
							{:else if conversation === null}
								<div class="note-line">Reading the conversation…</div>
							{:else}
								<div class="note-line">The conversation record does not hold this edit's text.</div>
							{/if}
						{:else if selected.change}
							{#each notesByHunk.loose as note (note)}<div class="note">{note}</div>{/each}
							{#if selected.change.binary}
								<div class="note-line">Binary file: open it in your diff tool.</div>
							{:else if selected.change.tooLarge}
								<div class="note-line">The diff is too large to show here: open it in your diff tool.</div>
							{:else if selected.change.hunks.length === 0}
								<div class="note-line">No line changed (mode or empty file).</div>
							{:else}
								{@render unified(selected.change.hunks, notesByHunk.notes, false)}
							{/if}
						{:else}
							<div class="note-line">{selected.outside ? `Outside the repository: git has no diff for it.${selected.edits.length > 0 ? ' Pick an edit above.' : ''}` : 'git shows no change left in this file.'}</div>
						{/if}
					</div>
				{:else}
					<div class="note-line">Pick a file.</div>
				{/if}
			</div>
		</div>
	{/if}
</section>

<style>
	.changes { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
	.head { display: flex; align-items: center; gap: 12px; padding: 12px 20px; border-bottom: 1px solid var(--border-muted); }
	.title { font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; flex: 0 1 auto; min-width: 0; }
	.head > .btn { flex: none; white-space: nowrap; }
	.sp { flex: 1; }
	.body { flex: 1; min-height: 0; display: grid; grid-template-columns: 300px minmax(0, 1fr); }
	.files { border-right: 1px solid var(--border-muted); display: flex; flex-direction: column; min-height: 0; }
	.lists { flex: 1; min-height: 0; overflow-y: auto; padding-bottom: 10px; }
	.pick-file { display: none; padding: 0 16px 10px; }
	.scope, .layout { display: flex; border: 1px solid var(--border-default); }
	.scope { margin: 14px 16px 12px; }
	.scope button, .layout button {
		flex: 1; font: 11px/1 var(--font-mono); letter-spacing: 0.06em; text-transform: uppercase;
		padding: 8px 10px; background: none; color: var(--text-secondary); border: 0; cursor: pointer; white-space: nowrap;
	}
	.scope button.on, .layout button.on { background: var(--text-primary); color: #000; }
	.scope button:disabled { color: var(--text-muted); cursor: default; }
	.sh { font: 11px var(--font-mono); letter-spacing: 0.1em; text-transform: uppercase; color: var(--text-muted); padding: 12px 16px 6px; }
	.file {
		display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 8px; width: 100%; text-align: left;
		font: 12px var(--font-mono); color: var(--text-description); background: none; border: 0;
		border-left: 2px solid transparent; padding: 6px 16px 6px 14px; cursor: pointer;
	}
	.file:hover { background: var(--bg-elevated); }
	.file.sel { background: var(--bg-card); border-left-color: var(--text-primary); color: var(--text-primary); }
	.file .p { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.file .n { white-space: nowrap; }
	.base { border-top: 1px solid var(--border-muted); padding: 0 16px 14px; font: 12px var(--font-mono); }
	.base .sh { padding-left: 0; }
	.base-line { color: var(--text-primary); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
	.base-src { color: var(--text-muted); margin: 2px 0 8px; }
	.diff { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
	.bar { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; padding: 12px 18px; border-bottom: 1px solid var(--border-muted); }
	.path { font: 600 13px var(--font-mono); color: var(--text-primary); min-width: 0; flex: 0 1 auto; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; direction: rtl; text-align: left; }
	.bar > .btn, .bar > .chip, .bar > .layout { flex: none; }
	@media (min-width: 900px) { .bar { flex-wrap: nowrap; } }
	.chip { font: 11px var(--font-mono); color: var(--text-secondary); border: 1px solid var(--border-default); padding: 2px 8px; }
	.chip.warn { color: var(--accent-amber); border-color: rgba(var(--accent-amber-rgb), 0.5); }
	.steps { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; padding: 8px 18px; border-bottom: 1px solid var(--border-muted); font: 11px var(--font-mono); }
	.steps .k { color: var(--text-muted); }
	.steps .hint { margin-left: auto; }
	.steps button { font: inherit; color: var(--text-secondary); background: none; border: 1px solid var(--border-default); padding: 3px 8px; cursor: pointer; }
	.steps button.flag { color: var(--accent-amber); border-color: rgba(var(--accent-amber-rgb), 0.6); }
	.steps button.cur { background: var(--bg-elevated); color: var(--text-primary); border-color: var(--text-primary); }
	.notice { padding: 6px 18px; font: 12px var(--font-mono); color: var(--accent-green); border-bottom: 1px solid var(--border-muted); }
	.notice.bad { color: var(--accent-red); }
	.lines { flex: 1; min-height: 0; overflow: auto; padding-bottom: 20px; font: 12px/1.6 var(--font-mono); }
	.hunk-head { padding: 5px 18px; color: #7f9cf5; background: rgba(127, 156, 245, 0.06); white-space: pre; }
	.hunk-head span { margin-left: 10px; color: var(--text-muted); }
	/* Long lines wrap (with the +/− marker hanging) so every line reads whole. */
	.ln { display: grid; grid-template-columns: 46px 46px minmax(0, 1fr); padding: 0 18px; white-space: pre-wrap; }
	.ln.single { grid-template-columns: 46px minmax(0, 1fr); }
	.ln.split { grid-template-columns: 40px minmax(0, 1fr) 40px minmax(0, 1fr); }
	.ln i { font-style: normal; color: var(--text-muted); text-align: right; padding-right: 10px; user-select: none; }
	.ln span { overflow-wrap: anywhere; padding-left: 2ch; text-indent: -2ch; }
	.ln.add, .ln span.add { background: rgba(91, 227, 160, 0.1); color: #b9f5d6; }
	.ln.del, .ln span.del { background: rgba(255, 122, 122, 0.1); color: #ffc4c4; }
	.ln span.none { background: rgba(255, 255, 255, 0.02); }
	.note { margin: 6px 18px; padding: 6px 10px; border: 1px solid var(--accent-amber); color: #f6c38f; font: 11.5px var(--font-mono); white-space: normal; }
	.note.top { margin-top: 10px; }
	.edit-head { padding: 10px 18px 4px; color: var(--text-secondary); font: 12px var(--font-mono); }
	.edit-head .x { color: var(--text-muted); }
	.link { font: inherit; background: none; border: 0; color: var(--text-secondary); text-decoration: underline; text-underline-offset: 3px; cursor: pointer; margin-left: 10px; }
	.note-line { padding: 12px 18px; color: var(--text-secondary); line-height: 1.5; }
	.note-line.bad { color: var(--accent-red); }
	.fl { color: var(--accent-amber); }
	.add { color: #5be3a0; }
	.del { color: #ff7a7a; }
	.x { color: var(--text-muted); }
	.btn {
		font-family: var(--font-mono); font-size: 11px; letter-spacing: 0.1em; text-transform: uppercase;
		border: 1px solid var(--border-default); padding: 7px 12px; color: var(--text-primary); background: none; cursor: pointer; white-space: nowrap;
	}
	.btn:hover { border-color: var(--text-primary); }

	@media (max-width: 900px) {
		.body { grid-template-columns: 1fr; grid-template-rows: auto minmax(0, 1fr); }
		.files { border-right: 0; border-bottom: 1px solid var(--border-muted); }
		.lists { display: none; }
		/* The base stays: one line with its picker. */
		.base { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; border-top: 0; padding: 0 14px 10px; }
		.base-src, .base.has-pick .base-line { display: none; }
		.base .sh { padding: 0; }
		.base-line { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 50%; }
		.wide { display: none; }
		.pick-file { display: block; }
		.head { padding: 10px 14px; }
		.bar, .steps { padding-left: 14px; padding-right: 14px; }
	}
</style>
