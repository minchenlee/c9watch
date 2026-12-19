<script lang="ts">
	// Settings › Review › Flags: the review card's danger rules. Built-ins
	// can be turned off or given another level; the person adds their own
	// paths and commands. Saved in review-flags.json, which `c9watch review`
	// reads too.
	import { onMount } from 'svelte';
	import Select, { type SelectOption } from './ui/Select.svelte';
	import { getReviewFlagRules, saveReviewFlagRules } from '$lib/api';
	import type { DangerBuiltinRule, DangerConfig, DangerCustomRule, DangerLevel, DangerSettings } from '$lib/types';

	type Setting = DangerLevel | 'off';
	type Kind = 'path' | 'command';
	interface Row extends DangerCustomRule { kind: Kind; key: number }

	let settings = $state<DangerSettings | null>(null);
	let rows = $state<Row[]>([]);
	let error = $state<string | null>(null);
	let nextKey = 0;

	const levelOptions: SelectOption<Setting>[] = [
		{ value: 'critical', label: 'Critical', marker: 'var(--accent-red)' },
		{ value: 'warning', label: 'Warning', marker: 'var(--accent-amber)' },
		{ value: 'off', label: 'Off', marker: null }
	];
	const customLevels = levelOptions.filter((o) => o.value !== 'off') as SelectOption<DangerLevel>[];
	const kindOptions: SelectOption<Kind>[] = [
		{ value: 'path', label: 'Path' },
		{ value: 'command', label: 'Command' }
	];

	function load(next: DangerSettings | null) {
		settings = next;
		if (!next) return;
		rows = [
			...next.config.paths.map((rule) => ({ ...rule, kind: 'path' as const, key: nextKey++ })),
			...next.config.commands.map((rule) => ({ ...rule, kind: 'command' as const, key: nextKey++ }))
		];
	}

	onMount(async () => {
		try {
			load(await getReviewFlagRules());
		} catch (e) {
			error = String(e);
		}
	});

	function settingOf(rule: DangerBuiltinRule): Setting {
		return settings?.config.builtin[rule.id] ?? rule.defaultLevel;
	}

	function configFrom(builtin: DangerConfig['builtin']): DangerConfig {
		const kept = rows.filter((row) => row.pattern.trim() !== '');
		const strip = ({ pattern, level, label }: Row): DangerCustomRule => ({ pattern: pattern.trim(), level, ...(label?.trim() ? { label: label.trim() } : {}) });
		return {
			paths: kept.filter((row) => row.kind === 'path').map(strip),
			commands: kept.filter((row) => row.kind === 'command').map(strip),
			builtin
		};
	}

	async function save(builtin = settings?.config.builtin ?? {}) {
		try {
			const saved = await saveReviewFlagRules(configFrom(builtin));
			if (saved && settings) {
				settings = saved;
			}
			error = null;
		} catch (e) {
			error = String(e);
		}
	}

	function setBuiltin(rule: DangerBuiltinRule, value: Setting) {
		const builtin = { ...(settings?.config.builtin ?? {}) };
		if (value === rule.defaultLevel) delete builtin[rule.id];
		else builtin[rule.id] = value;
		void save(builtin);
	}

	function addRow(kind: Kind) {
		rows = [...rows, { kind, pattern: '', level: 'warning', key: nextKey++ }];
	}

	function removeRow(key: number) {
		rows = rows.filter((row) => row.key !== key);
		void save();
	}

	let pathRules = $derived(settings?.builtins.filter((rule) => rule.kind === 'path') ?? []);
	let commandRules = $derived(settings?.builtins.filter((rule) => rule.kind === 'command') ?? []);
</script>

<section class="review-flags" aria-labelledby="review-flags-title">
	<header>
		<h3 id="review-flags-title">Flags</h3>
		<p>The review card flags sensitive paths and risky commands it finds in the session’s records, after the fact. Critical is a red flag, warning a yellow one.</p>
	</header>

	{#if settings === null && !error}
		<p class="muted">Loading…</p>
	{:else if settings}
		{#if settings.error}<p class="error" role="alert">{settings.error}. The built-in rules are in force; saving here replaces the file.</p>{/if}

		{#snippet builtinRows(list: DangerBuiltinRule[], heading: string)}
			<div class="group-head">{heading}</div>
			{#each list as rule (rule.id)}
				<div class="rule">
					<div class="what">
						<span class="label">{rule.kind === 'path' ? `Touched ${rule.label}` : rule.label}</span>
						<small>{rule.matches}</small>
					</div>
					<Select options={levelOptions} value={settingOf(rule)} ariaLabel={`Level of ${rule.label}`} onchange={(value) => setBuiltin(rule, value)} --select-height="28px" --select-font-size="12px" />
				</div>
			{/each}
		{/snippet}
		{@render builtinRows(pathRules, 'Sensitive paths')}
		{@render builtinRows(commandRules, 'Commands')}

		<div class="group-head">Your rules</div>
		<p class="hint">
			A path is a glob: <code>~/work/secrets</code> covers everything under it, <code>*.sqlite</code> matches a file name anywhere.
			A command matches its first words (<code>terraform apply</code>, <code>kubectl delete *</code>), or use <code>regex:</code> for the whole line.
		</p>
		{#each rows as row (row.key)}
			<div class="custom">
				<Select options={kindOptions} value={row.kind} ariaLabel="Path or command" onchange={(value) => { row.kind = value; void save(); }} --select-height="28px" --select-font-size="12px" />
				<input
					type="text"
					spellcheck="false"
					autocomplete="off"
					aria-label="Pattern"
					placeholder={row.kind === 'path' ? '~/work/secrets' : 'terraform apply'}
					bind:value={row.pattern}
					onchange={() => save()}
				/>
				<Select options={customLevels} value={row.level} ariaLabel="Level" onchange={(value) => { row.level = value; void save(); }} --select-height="28px" --select-font-size="12px" />
				<button type="button" class="remove" title="Remove this rule" aria-label="Remove this rule" onclick={() => removeRow(row.key)}>×</button>
			</div>
		{/each}
		<div class="add">
			<button type="button" class="btn" onclick={() => addRow('path')}>+ Path</button>
			<button type="button" class="btn" onclick={() => addRow('command')}>+ Command</button>
		</div>
		{#if settings.path}<p class="save-note">Saved in <code>{settings.path}</code>. <code>c9watch review</code> uses the same file.</p>{/if}
	{/if}
	{#if error}<p class="error" role="alert">{error}</p>{/if}
</section>

<style>
	.review-flags { width: 100%; margin-top: var(--space-xl); color: var(--text-primary); font: 14px/1.5 var(--font-sans); }
	header { margin-bottom: var(--space-md); }
	h3 { margin: 0 0 var(--space-sm); font: 600 13px/1.5 var(--font-pixel); text-transform: uppercase; letter-spacing: .1em; }
	p { margin: 0; }
	header p, small, .save-note, .hint, .muted { color: var(--text-description); font-size: 13px; line-height: 1.55; }
	.group-head { margin-top: var(--space-lg); padding-bottom: 6px; border-bottom: 1px solid var(--border-default); color: var(--text-secondary); font: 600 11px/1.5 var(--font-mono); text-transform: uppercase; letter-spacing: .08em; }
	.rule { display: flex; align-items: center; justify-content: space-between; gap: var(--space-xl); padding: 8px 0; border-bottom: 1px solid var(--border-muted); }
	.what { min-width: 0; }
	.label { display: block; font-size: 13px; }
	small { display: block; max-width: 520px; font-size: 12px; }
	.hint { margin: var(--space-sm) 0; }
	.custom { display: grid; grid-template-columns: 110px 1fr 120px 28px; gap: var(--space-sm); align-items: center; padding: 6px 0; }
	.custom input { height: 28px; box-sizing: border-box; font: 12px/1.4 var(--font-mono); color: var(--text-primary); background: var(--bg-card); border: 1px solid var(--border-default); padding: 0 8px; min-width: 0; }
	.custom input:focus-visible { outline: 1px solid var(--border-focus); outline-offset: 0; }
	.remove { width: 28px; height: 28px; border: 1px solid var(--border-default); background: none; color: var(--text-secondary); cursor: pointer; font-size: 14px; line-height: 1; }
	.remove:hover { color: var(--accent-red); border-color: var(--accent-red); }
	.add { display: flex; gap: var(--space-sm); margin-top: var(--space-sm); }
	.btn { height: 28px; padding: 0 10px; border: 1px solid var(--border-default); background: var(--bg-card); color: var(--text-primary); font: 12px/1 var(--font-mono); cursor: pointer; }
	.btn:hover { border-color: var(--border-focus); }
	code { font-family: var(--font-mono); font-size: 12px; color: var(--text-primary); }
	.save-note { margin-top: var(--space-lg); }
	.error { margin-top: var(--space-sm); color: var(--accent-red); }
	@media (max-width: 640px) {
		.rule { align-items: flex-start; flex-wrap: wrap; gap: var(--space-sm); }
		.custom { grid-template-columns: 1fr 28px; }
	}
</style>
