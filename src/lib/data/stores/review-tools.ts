/**
 * Where the REVIEW tab opens files and diffs (Settings › Review): the
 * person's editor and diff tool, or a command of their own. Kept in this
 * browser's storage, like the other display settings; the desktop runs
 * the program, never a shell.
 */
import { browser } from '$app/environment';
import { writable } from 'svelte/store';
import type { DiffToolChoice, EditorChoice } from '../api';

export type EditorKind = 'auto' | 'system' | 'vsCode' | 'cursor' | 'zed' | 'custom';
export type DiffToolKind = 'git' | 'vsCode' | 'cursor' | 'zed' | 'custom';
/** What the Changes view shows first. */
export type ChangesScope = 'session' | 'edit';

export interface ReviewToolPreferences {
	editor: EditorKind;
	/** `{file}` and `{line}` are replaced. */
	editorCommand: string;
	diffTool: DiffToolKind;
	/** `$LOCAL` and `$REMOTE` are replaced (files, or folders for several). */
	diffCommand: string;
	diffLayout: 'unified' | 'split';
}

export const editorLabels: Record<EditorKind, string> = {
	auto: 'Auto (the editor the session runs in)',
	system: 'Default app',
	vsCode: 'VS Code',
	cursor: 'Cursor',
	zed: 'Zed',
	custom: 'Custom command'
};
export const diffToolLabels: Record<DiffToolKind, string> = {
	git: 'git difftool (your diff.tool)',
	vsCode: 'VS Code',
	cursor: 'Cursor',
	zed: 'Zed',
	custom: 'Custom command'
};

export const defaultReviewToolPreferences: ReviewToolPreferences = {
	editor: 'auto',
	editorCommand: 'subl {file}:{line}',
	diffTool: 'git',
	diffCommand: 'ksdiff --partial-changeset --wait $LOCAL $REMOTE',
	diffLayout: 'unified'
};

const key = 'c9watch.reviewTools.v1';
const editors = Object.keys(editorLabels) as EditorKind[];
const diffTools = Object.keys(diffToolLabels) as DiffToolKind[];

export function normalizeReviewToolPreferences(value: unknown): ReviewToolPreferences {
	const raw = value && typeof value === 'object' ? (value as Partial<ReviewToolPreferences>) : {};
	const d = defaultReviewToolPreferences;
	return {
		editor: editors.includes(raw.editor as EditorKind) ? (raw.editor as EditorKind) : d.editor,
		editorCommand: typeof raw.editorCommand === 'string' ? raw.editorCommand : d.editorCommand,
		diffTool: diffTools.includes(raw.diffTool as DiffToolKind) ? (raw.diffTool as DiffToolKind) : d.diffTool,
		diffCommand: typeof raw.diffCommand === 'string' ? raw.diffCommand : d.diffCommand,
		diffLayout: raw.diffLayout === 'split' ? 'split' : 'unified'
	};
}

function read(): ReviewToolPreferences {
	try {
		return normalizeReviewToolPreferences(JSON.parse(localStorage.getItem(key) ?? 'null'));
	} catch {
		return normalizeReviewToolPreferences(null);
	}
}

export const reviewToolPreferences = writable(browser ? read() : normalizeReviewToolPreferences(null));

export function saveReviewToolPreferences(change: Partial<ReviewToolPreferences>): string | null {
	let next = normalizeReviewToolPreferences(null);
	reviewToolPreferences.update((current) => (next = normalizeReviewToolPreferences({ ...current, ...change })));
	try {
		localStorage.setItem(key, JSON.stringify(next));
		return null;
	} catch {
		return 'Could not save the setting. Please try again.';
	}
}

export function editorChoice(prefs: ReviewToolPreferences): EditorChoice {
	return prefs.editor === 'custom' ? { kind: 'custom', command: prefs.editorCommand } : { kind: prefs.editor };
}

export function diffToolChoice(prefs: ReviewToolPreferences): DiffToolChoice {
	return prefs.diffTool === 'custom' ? { kind: 'custom', command: prefs.diffCommand } : { kind: prefs.diffTool };
}

/** The name a button shows: "Open in Cursor", "Diff in Kaleidoscope". */
export function editorName(prefs: ReviewToolPreferences): string {
	switch (prefs.editor) {
		case 'vsCode': return 'VS Code';
		case 'cursor': return 'Cursor';
		case 'zed': return 'Zed';
		case 'custom': return prefs.editorCommand.trim().split(/\s+/)[0]?.split('/').pop() || 'editor';
		default: return 'editor';
	}
}

const knownGitTools: Record<string, string> = {
	kaleidoscope: 'Kaleidoscope',
	ksdiff: 'Kaleidoscope',
	opendiff: 'FileMerge',
	filemerge: 'FileMerge',
	bc: 'Beyond Compare',
	bc3: 'Beyond Compare',
	bc4: 'Beyond Compare',
	vscode: 'VS Code',
	meld: 'Meld',
	vimdiff: 'vimdiff',
	nvimdiff: 'nvimdiff',
	p4merge: 'P4Merge',
	deltawalker: 'DeltaWalker',
	smerge: 'Sublime Merge',
	araxis: 'Araxis'
};

export function diffToolName(prefs: ReviewToolPreferences, gitTool: string | null): string {
	switch (prefs.diffTool) {
		case 'git': return gitTool ? (knownGitTools[gitTool.toLowerCase()] ?? gitTool) : 'diff tool';
		case 'vsCode': return 'VS Code';
		case 'cursor': return 'Cursor';
		case 'zed': return 'Zed';
		default: return prefs.diffCommand.trim().split(/\s+/)[0]?.split('/').pop() || 'diff tool';
	}
}

if (browser) {
	window.addEventListener('storage', (event) => {
		if (event.key === key || event.key === null) reviewToolPreferences.set(read());
	});
}
