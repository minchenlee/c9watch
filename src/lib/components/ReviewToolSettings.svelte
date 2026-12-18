<script lang="ts">
	// Settings › Review: where the REVIEW tab opens a file ("Open in …") and
	// a diff ("Diff in …"). The desktop runs the program itself, never a shell.
	import { onMount } from 'svelte';
	import Select from './ui/Select.svelte';
	import { getGitDiffTool } from '$lib/api';
	import {
		reviewToolPreferences,
		saveReviewToolPreferences,
		editorLabels,
		diffToolLabels,
		diffToolName,
		type EditorKind,
		type DiffToolKind
	} from '$lib/stores/review-tools';

	let error = $state<string | null>(null);
	let gitTool = $state<string | null>(null);

	onMount(async () => {
		try {
			gitTool = await getGitDiffTool();
		} catch {
			gitTool = null;
		}
	});

	const editorOptions = (Object.keys(editorLabels) as EditorKind[]).map((value) => ({ value, label: editorLabels[value] }));
	const diffOptions = (Object.keys(diffToolLabels) as DiffToolKind[]).map((value) => ({ value, label: diffToolLabels[value] }));
</script>

<section class="review-tools" aria-labelledby="review-tools-title">
	<header>
		<h2 id="review-tools-title">Review</h2>
		<p>Where the REVIEW tab’s Changes view opens a file and a diff.</p>
	</header>

	<div class="setting-row">
		<div id="review-editor">Open files in<small>Opens the file at the changed line. Auto uses VS Code, Cursor or Zed when the session runs in one, else the default app.</small></div>
		<Select options={editorOptions} value={$reviewToolPreferences.editor} ariaLabel="Open files in" onchange={(editor) => (error = saveReviewToolPreferences({ editor }))} />
	</div>
	{#if $reviewToolPreferences.editor === 'custom'}
		<label class="command">
			<span>Editor command <small><code>{'{file}'}</code> and <code>{'{line}'}</code> are replaced. Runs without a shell.</small></span>
			<input
				type="text"
				spellcheck="false"
				autocomplete="off"
				value={$reviewToolPreferences.editorCommand}
				placeholder={'subl {file}:{line}'}
				onchange={(event) => (error = saveReviewToolPreferences({ editorCommand: event.currentTarget.value }))}
			/>
		</label>
	{/if}

	<div class="setting-row">
		<div id="review-diff">Open diffs in<small>
			{#if $reviewToolPreferences.diffTool === 'git'}
				{gitTool ? `git is set to ${diffToolName($reviewToolPreferences, gitTool)} (diff.tool = ${gitTool}).` : 'git has no diff.tool set: run git config --global diff.tool <name>, or pick another option.'}
			{:else if $reviewToolPreferences.diffTool === 'vsCode' || $reviewToolPreferences.diffTool === 'cursor'}
				One tab per file.
			{:else if $reviewToolPreferences.diffTool === 'zed'}
				Several files open as one multi-file diff.
			{:else}
				Use the tool’s wait flag, so the copies it reads stay until it closes.
			{/if}
		</small></div>
		<Select options={diffOptions} value={$reviewToolPreferences.diffTool} ariaLabel="Open diffs in" onchange={(diffTool) => (error = saveReviewToolPreferences({ diffTool }))} />
	</div>
	{#if $reviewToolPreferences.diffTool === 'custom'}
		<label class="command">
			<span>Diff command <small><code>$LOCAL</code> is the file before, <code>$REMOTE</code> after (folders when several files). Runs without a shell.</small></span>
			<input
				type="text"
				spellcheck="false"
				autocomplete="off"
				value={$reviewToolPreferences.diffCommand}
				placeholder="ksdiff --wait $LOCAL $REMOTE"
				onchange={(event) => (error = saveReviewToolPreferences({ diffCommand: event.currentTarget.value }))}
			/>
		</label>
	{/if}

	<p class="save-note">Changes are saved automatically.</p>
	{#if error}<p class="error" role="alert">{error}</p>{/if}
</section>

<style>
	.review-tools { width: 100%; color: var(--text-primary); font: 14px/1.5 var(--font-sans); }
	header { margin-bottom: var(--space-lg); }
	h2 { margin: 0 0 var(--space-sm); font: 600 13px/1.5 var(--font-pixel); text-transform: uppercase; letter-spacing: .1em; }
	p { margin: 0; }
	header p, small, .save-note { color: var(--text-description); font-size: 13px; line-height: 1.55; }
	small { display: block; max-width: 460px; }
	.setting-row { display: flex; align-items: center; justify-content: space-between; gap: var(--space-xl); padding: var(--space-lg) 0; border-bottom: 1px solid var(--border-default); }
	.command { display: flex; flex-direction: column; gap: 6px; padding: var(--space-md) 0 var(--space-lg); border-bottom: 1px solid var(--border-default); }
	.command input { font: 13px/1.4 var(--font-mono); color: var(--text-primary); background: var(--bg-card); border: 1px solid var(--border-default); padding: 8px 10px; }
	.command input:focus-visible { outline: 1px solid var(--border-focus); outline-offset: 0; }
	code { font-family: var(--font-mono); font-size: 12px; color: var(--text-primary); }
	.save-note { margin-top: var(--space-lg); }
	.error { margin-top: var(--space-sm); color: var(--accent-red); }
	@media (max-width: 640px) { .setting-row { align-items: flex-start; flex-wrap: wrap; gap: var(--space-md); } }
</style>
