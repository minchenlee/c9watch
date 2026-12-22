<script lang="ts">
	import type { Session } from '$lib/types';
	import { SessionStatus } from '$lib/types';
	import { sessionDisplayTitle } from '$lib/session-utils';
	import { providerFilterLabel, providerOf } from '$lib/provider';
	import { resumeCommand } from '$lib/resume-command';
	import Dialog from './ui/Dialog.svelte';

	interface Props {
		session: Session;
		onconfirm: () => void;
		oncancel: () => void;
	}

	let { session, onconfirm, oncancel }: Props = $props();

	let name = $derived(providerFilterLabel(providerOf(session)));
	let resumable = $derived(resumeCommand(session.provider, session.id, session.projectPath) !== null);
</script>

<Dialog title={`Stop “${sessionDisplayTitle(session) || session.sessionName}”?`} onclose={oncancel}>
	<p>
		{#if session.status === SessionStatus.Working}
			It is working right now. This ends its {name} process, and the turn in progress is lost.
		{:else}
			This ends its {name} process.
		{/if}
		{#if resumable}The conversation is kept, and you can resume it later.{/if}
	</p>
	{#snippet actions()}
		<button type="button" data-autofocus onclick={oncancel}>Keep running</button>
		<button type="button" class="danger" onclick={onconfirm}>Stop session</button>
	{/snippet}
</Dialog>
