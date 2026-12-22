<script module lang="ts">
	export interface FoundMessage {
		index: number;
		phrase: string;
	}
</script>

<script lang="ts">
	import { tick } from 'svelte';
	import type { Message } from '$lib/types';
	import { isMessageVisible } from '$lib/message-filters';
	import { phraseMatch } from '$lib/text-search';
	import { isComposing } from '$lib/ime';

	/**
	 * ⌘F inside a conversation. It searches every loaded message, also the
	 * ones the sliding window has not drawn, and steps from message to
	 * message, newest first: the end is what is on screen when it opens.
	 */
	interface Props {
		messages: readonly Message[];
		container: HTMLElement | undefined;
		showTools: boolean;
		showThinking: boolean;
		/** The call that shows a result, by the result's index. */
		shownIn?: ReadonlyMap<number, number>;
		/** Draws the message at `index` and scrolls to it. */
		onjump: (index: number) => Promise<void>;
		/** The match being looked at: its tool row opens to show the words. */
		found?: FoundMessage | null;
		/** The find box is not available now (another view covers the messages). */
		disabled?: boolean;
	}

	let { messages, container, showTools, showThinking, shownIn, onjump, found = $bindable(null), disabled = false }: Props = $props();

	let open = $state(false);
	let query = $state('');
	let input = $state<HTMLInputElement>();
	let current = $state<number | null>(null);

	let hits = $derived.by(() => {
		const phrase = query.trim();
		if (!open || !phrase) return [];
		const rows = new Set<number>();
		messages.forEach((message, index) => {
			if (isMessageVisible(message, showTools, showThinking) && phraseMatch(message.content ?? '', phrase)) rows.add(shownIn?.get(index) ?? index);
		});
		return [...rows].sort((a, b) => a - b);
	});
	let position = $derived(current === null ? -1 : hits.indexOf(current));

	const HIGHLIGHT = 'c9-find';
	const highlights = typeof CSS !== 'undefined' && 'highlights' in CSS ? (CSS as unknown as { highlights: Map<string, unknown> }).highlights : null;

	/** Where the phrase is in the drawn text under `root`. */
	function rangesIn(root: Node, phrase: string): Range[] {
		const ranges: Range[] = [];
		const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
		while (walker.nextNode()) {
			const node = walker.currentNode;
			const text = (node.nodeValue ?? '').toLowerCase();
			for (let at = text.indexOf(phrase); at >= 0; at = text.indexOf(phrase, at + phrase.length)) {
				if (at + phrase.length > (node.nodeValue ?? '').length) break;
				const range = document.createRange();
				range.setStart(node, at);
				range.setEnd(node, at + phrase.length);
				ranges.push(range);
			}
		}
		return ranges;
	}

	/** Marks the words in the drawn messages without touching their DOM. */
	function paint() {
		const HighlightClass = (globalThis as { Highlight?: new (...ranges: Range[]) => unknown }).Highlight;
		if (!highlights || !HighlightClass) return;
		highlights.delete(HIGHLIGHT);
		const phrase = query.trim().toLowerCase();
		if (!open || !phrase || !container) return;
		const ranges = rangesIn(container, phrase);
		if (ranges.length > 0) highlights.set(HIGHLIGHT, new HighlightClass(...ranges));
	}

	/** The boxes that scroll around `node`, innermost first, up to the conversation. */
	function scrollersOf(node: Node, outermost: HTMLElement): HTMLElement[] {
		const boxes: HTMLElement[] = [];
		for (let box = node.parentElement; box && box !== outermost; box = box.parentElement) {
			if (box.scrollHeight > box.clientHeight && /auto|scroll/.test(getComputedStyle(box).overflowY)) boxes.push(box);
		}
		return [...boxes, outermost];
	}

	/** Scrolls to the words themselves: a message, an output or a diff can be long. */
	function showWords(row: Element | null | undefined) {
		const range = row && rangesIn(row, query.trim().toLowerCase())[0];
		if (!range || !container) return;
		for (const scroller of scrollersOf(range.startContainer, container)) {
			const words = range.getBoundingClientRect();
			const view = scroller.getBoundingClientRect();
			if (words.top < view.top || words.bottom > view.bottom) {
				scroller.scrollTop += words.top - view.top - scroller.clientHeight / 2;
			}
		}
	}

	function unmark() {
		container?.querySelectorAll('.find-current').forEach((node) => node.classList.remove('find-current'));
	}

	async function jump(index: number) {
		current = index;
		found = { index, phrase: query.trim() };
		await onjump(index);
		await tick();
		if (current !== index) return;
		unmark();
		const row = container?.querySelector(`[data-msg-index="${index}"]`);
		row?.classList.add('find-current');
		paint();
		showWords(row);
	}

	function step(delta: 1 | -1) {
		if (hits.length === 0) return;
		const at = position < 0 ? (delta > 0 ? 0 : hits.length - 1) : (position + delta + hits.length) % hits.length;
		void jump(hits[at]);
	}

	async function show() {
		open = true;
		await tick();
		input?.focus();
		input?.select();
	}

	function close() {
		open = false;
		current = null;
		found = null;
		unmark();
		paint();
	}

	// A new query starts from its newest match. Later messages do not move it.
	let searched = '';
	$effect(() => {
		const phrase = open ? query.trim() : '';
		const indexes = hits;
		if (phrase === searched) return;
		searched = phrase;
		if (phrase && indexes.length > 0) void jump(indexes[indexes.length - 1]);
		else {
			current = null;
			found = null;
			unmark();
			paint();
		}
	});

	$effect(() => () => { highlights?.delete(HIGHLIGHT); found = null; });

	function onWindowKey(event: KeyboardEvent) {
		if (event.defaultPrevented || disabled) return;
		const target = event.target as HTMLElement | null;
		const typing = !!target && ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName);
		const find = event.key.toLowerCase() === 'f' && (event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey;
		if (find || (event.key === '/' && !typing && !event.metaKey && !event.ctrlKey)) {
			event.preventDefault();
			void show();
		}
	}

	function onInputKey(event: KeyboardEvent) {
		if (isComposing(event)) return;
		if (event.key === 'Escape') {
			event.preventDefault();
			event.stopPropagation();
			close();
		} else if (event.key === 'Enter') {
			event.preventDefault();
			// Upwards through the conversation, like the starting point.
			step(event.shiftKey ? 1 : -1);
		}
	}
</script>

<svelte:window onkeydown={onWindowKey} />

{#if open && !disabled}
	<div class="find" role="search">
		<input
			bind:this={input}
			bind:value={query}
			type="text"
			placeholder="Find in conversation"
			aria-label="Find in conversation"
			onkeydown={onInputKey}
		/>
		<span class="count" role="status">
			{#if query.trim()}{hits.length === 0 ? 'No matches' : `${hits.length - Math.max(position, 0)} of ${hits.length}`}{/if}
		</span>
		<button type="button" onclick={() => step(-1)} disabled={hits.length === 0} title="Earlier match (Enter)" aria-label="Earlier match">↑</button>
		<button type="button" onclick={() => step(1)} disabled={hits.length === 0} title="Later match (Shift+Enter)" aria-label="Later match">↓</button>
		<button type="button" onclick={close} title="Close (Esc)" aria-label="Close find">✕</button>
	</div>
{/if}

<style>
	.find {
		flex-shrink: 0;
		display: flex;
		align-items: center;
		gap: var(--space-xs);
		padding: var(--space-sm) var(--space-xl);
		border-bottom: 1px solid var(--border-default);
		background: var(--bg-elevated);
	}

	input {
		flex: 1;
		min-width: 0;
		padding: 5px 0;
		border: none;
		outline: none;
		font-size: 14px;
	}

	input::placeholder { color: var(--text-muted); }
	.count { padding: 0 var(--space-sm); font-family: var(--font-mono); font-size: 12px; color: var(--text-secondary); white-space: nowrap; }
	button { width: 28px; height: 28px; color: var(--text-secondary); }
	button:hover:not(:disabled) { color: var(--text-primary); }
	button:disabled { opacity: 0.4; cursor: default; }

	:global(::highlight(c9-find)) { background-color: rgba(255, 255, 255, 0.24); color: var(--text-primary); }
	:global(.find-current) { outline: 1px solid var(--text-primary); outline-offset: 4px; }
</style>
