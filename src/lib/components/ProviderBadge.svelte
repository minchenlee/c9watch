<script lang="ts">
	import type { SessionProvider, SessionSurface } from '$lib/types';
	import { providerColor, providerLabel, providerOf, reportedSourceOf, surfaceLabel } from '$lib/provider';

	interface Props {
		provider?: SessionProvider;
		surface?: SessionSurface;
		compact?: boolean;
		noun?: string;
		/** Provider `reported`: the source name, shown as given. */
		reportedSource?: string | null;
	}

	let { provider = 'claudeCode', surface, compact = false, noun = 'session', reportedSource = null }: Props = $props();
	let normalized = $derived<SessionProvider>(providerOf({ provider }));
	let surfaceText = $derived(normalized === 'codex' ? surfaceLabel(surface) : null);
	let color = $derived(providerColor(normalized));
	let label = $derived(reportedSourceOf({ provider: normalized, reportedSource }) ?? providerLabel(normalized));
</script>

<span class="provider-stack" class:compact aria-label={`${label} ${noun}${surfaceText ? `, ${surfaceText}` : ''}`}>
	<span class="provider-badge" class:reported={normalized === 'reported'} class:colored={color !== null} style:--provider-color={color}>{label}</span>
	{#if surfaceText}<span class="surface-badge">{surfaceText}</span>{/if}
</span>

<style>
	/* Never squeezed: a shrunk stack lets its nowrap text spill over the next badge. */
	.provider-stack { display: inline-flex; align-items: center; gap: 5px; flex-shrink: 0; }
	.provider-badge, .surface-badge {
		display: inline-flex; align-items: center; height: 18px; padding: 0 6px;
		border: 1px solid var(--border-default); 
		font-family: var(--font-mono); font-size: 9px; font-weight: 600; line-height: 1;
		letter-spacing: .06em; white-space: nowrap; color: var(--text-muted);
		background: color-mix(in srgb, var(--bg-elevated) 86%, transparent);
	}
	/* The registry colour (`providerColor`); reported sources keep the base. */
	.provider-badge.colored { color: var(--provider-color); border-color: color-mix(in srgb, var(--provider-color) 45%, var(--border-default)); }
	.provider-badge.reported { color: var(--text-secondary); border-color: var(--border-default); max-width: 24ch; overflow: hidden; text-overflow: ellipsis; }
	.surface-badge { height: 16px; padding: 0 4px; border-color: var(--border-default); border-style: dashed; font-size: 8px; color: var(--text-secondary); }
	.compact .provider-badge { height: 16px; padding: 0 5px; font-size: 8px; }
	.compact .surface-badge { display: none; }
</style>
