<script lang="ts">
	import { untrack } from 'svelte';
	import type { Session } from '$lib/types';
	import { sessionDisplayTitle } from '$lib/session-utils';
	import Dialog from './ui/Dialog.svelte';

	interface Props {
		session: Session;
		/** Saves the name; rejects with the reason when it cannot. */
		onsave: (name: string) => Promise<void>;
		onclose: () => void;
	}

	let { session, onsave, onclose }: Props = $props();

	const MAX_LENGTH = 120;
	let name = $state(untrack(currentName));
	let saving = $state(false);
	let error = $state<string | null>(null);
	let clean = $derived(name.replace(/\s+/g, ' ').trim());

	/** The first prompt can stand in for a title; it is no name to edit. */
	function currentName(): string {
		const title = sessionDisplayTitle(session);
		return title === session.firstPrompt ? '' : (title ?? '').slice(0, MAX_LENGTH);
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		if (!clean || saving) return;
		saving = true;
		error = null;
		try {
			await onsave(clean);
			onclose();
		} catch (reason) {
			error = reason instanceof Error ? reason.message : String(reason);
		} finally {
			saving = false;
		}
	}

	function selectAll(node: HTMLInputElement) {
		node.select();
	}
</script>

<Dialog title="Rename session" {onclose}>
	<form id="rename-session" onsubmit={save}>
		<input
			data-autofocus
			type="text"
			aria-label="Session name"
			placeholder={session.firstPrompt || session.sessionName}
			maxlength={MAX_LENGTH}
			bind:value={name}
			use:selectAll
		/>
	</form>
	<p>Shown here, in History, and in Claude Code’s own session list.</p>
	{#if error}<p class="error" role="alert">Could not rename: {error}</p>{/if}
	{#snippet actions()}
		<button type="button" onclick={onclose}>Cancel</button>
		<button type="submit" form="rename-session" class="main" disabled={!clean || saving}>{saving ? 'Saving…' : 'Save'}</button>
	{/snippet}
</Dialog>

<style>
	input {
		width: 100%;
		padding: 9px 11px;
		background: var(--bg-elevated);
		border: 1px solid var(--border-default);
		border-radius: var(--radius-md);
		font-size: 14px;
		color: var(--text-primary);
		outline: none;
	}

	input:focus { border-color: var(--border-focus); }
	input::placeholder { color: var(--text-muted); }
	.error { color: var(--accent-red); }
</style>
