<script lang="ts">
	import Dialog from './ui/Dialog.svelte';

	let { onclose }: { onclose: () => void } = $props();

	const mod = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘' : 'Ctrl';

	const groups: { title: string; keys: [string[], string][] }[] = [
		{
			title: 'Anywhere',
			keys: [
				[[mod, '1–6'], 'Switch tab'],
				[[mod, ','], 'Settings'],
				[[mod, 'F'], 'Find in this view'],
				[['?'], 'This list'],
				[['Esc'], 'Close']
			]
		},
		{
			title: 'Monitor',
			keys: [
				[['N'], 'Next session waiting for you'],
				[['↑', '↓', '←', '→'], 'Move between sessions'],
				[['Enter'], 'Open the conversation'],
				[['O'], 'Go to its terminal'],
				[['1–9'], 'Open the first nine'],
				[['/'], 'Find a session']
			]
		},
		{
			title: 'In a conversation',
			keys: [
				[['N'], 'Next session waiting for you'],
				[['O'], 'Go to its terminal'],
				[['Enter'], 'Next match while finding'],
				[['Shift', 'Enter'], 'Previous match']
			]
		},
		{
			title: 'History',
			keys: [
				[['/'], 'Search'],
				[['↑', '↓'], 'Move between results'],
				[['Enter'], 'Open']
			]
		}
	];
</script>

<Dialog title="Keyboard shortcuts" {onclose} wide>
	<div class="groups">
		{#each groups as group (group.title)}
			<section>
				<h3>{group.title}</h3>
				<dl>
					{#each group.keys as [keys, what] (what)}
						<div>
							<dt>{#each keys as key (key)}<kbd>{key}</kbd>{/each}</dt>
							<dd>{what}</dd>
						</div>
					{/each}
				</dl>
			</section>
		{/each}
	</div>
	{#snippet actions()}
		<button type="button" data-autofocus onclick={onclose}>Close</button>
	{/snippet}
</Dialog>

<style>
	.groups { display: grid; grid-template-columns: repeat(auto-fit, minmax(240px, 1fr)); gap: var(--space-xl); }
	h3 { margin-bottom: var(--space-sm); font-size: 12px; letter-spacing: 0; color: var(--text-secondary); }
	dl > div { display: flex; align-items: center; justify-content: space-between; gap: var(--space-md); padding: 4px 0; }
	dt { display: flex; gap: 4px; order: 2; flex-shrink: 0; }
	dd { color: var(--text-primary); }
	kbd { min-width: 20px; padding: 1px 5px; border: 1px solid var(--border-default); border-radius: var(--radius-sm); font-size: 11px; text-align: center; color: var(--text-secondary); }
</style>
