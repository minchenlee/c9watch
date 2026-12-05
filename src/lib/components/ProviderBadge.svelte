<script lang="ts">
	import type { SessionProvider, SessionSurface } from '$lib/types';
	import { providerLabel, providerOf, reportedSourceOf, surfaceLabel } from '$lib/provider';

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
	let label = $derived(reportedSourceOf({ provider: normalized, reportedSource }) ?? providerLabel(normalized));
</script>

<span class="provider-stack" class:compact aria-label={`${label} ${noun}${surfaceText ? `, ${surfaceText}` : ''}`}>
	<span class="provider-badge" class:claudeCode={normalized === 'claudeCode'} class:codex={normalized === 'codex'} class:cursor={normalized === 'cursor'} class:pi={normalized === 'pi'} class:opencode={normalized === 'opencode'} class:reported={normalized === 'reported'}>{label}</span>
	{#if surfaceText}<span class="surface-badge">{surfaceText}</span>{/if}
</span>

<style>
	/* Never squeezed: a shrunk stack lets its nowrap text spill over the next badge. */
	.provider-stack { display: inline-flex; align-items: center; gap: 5px; flex-shrink: 0; }
	.provider-badge, .surface-badge {
		display: inline-flex; align-items: center; height: 18px; padding: 0 6px;
		border: 1px solid var(--border-default); border-radius: 2px;
		font-family: var(--font-mono); font-size: 8px; font-weight: 700;
		letter-spacing: .08em; white-space: nowrap; color: var(--text-muted);
		background: color-mix(in srgb, var(--bg-elevated) 86%, transparent);
	}
	/* A provider with no colour of its own keeps the base: muted, as in the macOS widget. */
	.provider-badge.claudeCode { color: var(--accent-amber); border-color: color-mix(in srgb, var(--accent-amber) 55%, var(--border-default)); }
	.provider-badge.codex { color: var(--accent-blue); border-color: color-mix(in srgb, var(--accent-blue) 55%, var(--border-default)); }
	.provider-badge.cursor { color: var(--accent-purple); border-color: color-mix(in srgb, var(--accent-purple) 55%, var(--border-default)); }
	.provider-badge.pi { color: var(--accent-green); border-color: color-mix(in srgb, var(--accent-green) 55%, var(--border-default)); }
	.provider-badge.opencode { color: var(--accent-pink); border-color: color-mix(in srgb, var(--accent-pink) 55%, var(--border-default)); }
	.provider-badge.reported { color: var(--text-secondary); border-color: var(--border-default); max-width: 24ch; overflow: hidden; text-overflow: ellipsis; }
	.surface-badge { height: 16px; padding: 0 4px; border-color: var(--border-default); border-style: dashed; font-size: 7px; color: var(--text-secondary); }
	.compact .provider-badge { height: 16px; font-size: 7px; }
	.compact .surface-badge { display: none; }
</style>
