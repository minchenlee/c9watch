/**
 * Shared helpers for displaying session cost and token counts.
 * Used by CostTracker, SessionCard, and the overlay components.
 */

import type { CostData, SessionCostRecord } from './types';
import { providerSessionKey } from './provider';
import { isCostAvailable } from './cost-semantics';

export type CostMode = 'usd' | 'tokens';

/** Format a dollar amount with at most 2 decimals, adapting to small values. */
export function formatCost(usd: number): string {
	if (!isFinite(usd) || usd <= 0) return '$0.00';
	if (usd < 0.01) return '<$0.01';
	if (usd < 1) return '$' + usd.toFixed(2);
	if (usd < 100) return '$' + usd.toFixed(2);
	return '$' + usd.toFixed(0);
}

/** Format a token count with k/M suffix for compact display. */
export function formatTokens(tokens: number): string {
	if (!isFinite(tokens) || tokens <= 0) return '0';
	if (tokens < 1000) return String(Math.round(tokens));
	if (tokens < 10_000) return (tokens / 1000).toFixed(1) + 'k';
	if (tokens < 1_000_000) return Math.round(tokens / 1000) + 'k';
	if (tokens < 10_000_000) return (tokens / 1_000_000).toFixed(2) + 'M';
	return (tokens / 1_000_000).toFixed(1) + 'M';
}

/** Render either the USD cost or the token count, depending on mode. */
export function formatCostOrTokens(usd: number, tokens: number, mode: CostMode, costAvailable = true): string {
	if (mode === 'usd' && !costAvailable) return 'UNPRICED';
	return mode === 'usd' ? formatCost(usd) : formatTokens(tokens);
}

/**
 * Build a map of sessionId -> aggregated cost record from the CostData payload.
 * A session can appear on multiple days (split per date); we sum cost and
 * totalTokens across days and models. The model shown is the one that cost
 * the most on the session's latest day. The cost is that of the priced
 * models; it is unavailable only when none has a price.
 */
export function buildSessionCostMap(data: CostData | null): Map<string, SessionCostRecord> {
	const map = new Map<string, SessionCostRecord>();
	if (!data) return map;
	/** What the shown model cost on the latest day. */
	const shownCost = new Map<string, number>();

	for (const day of data.dailyCosts) {
		for (const rec of day.sessions) {
			const key = providerSessionKey(rec.provider, rec.sessionId);
			const existing = map.get(key);
			if (!existing) {
				map.set(key, { ...rec });
				shownCost.set(key, rec.cost);
			} else {
				existing.cost += rec.cost;
				existing.totalTokens += rec.totalTokens;
				existing.inputTokens = (existing.inputTokens || 0) + (rec.inputTokens || 0);
				existing.cachedInputTokens = (existing.cachedInputTokens || 0) + (rec.cachedInputTokens || 0);
				existing.outputTokens = (existing.outputTokens || 0) + (rec.outputTokens || 0);
				existing.reasoningOutputTokens = (existing.reasoningOutputTokens || 0) + (rec.reasoningOutputTokens || 0);
				existing.costAvailable = isCostAvailable(existing) || isCostAvailable(rec);
				if (rec.date > existing.date || (rec.date === existing.date && rec.cost > shownCost.get(key)!)) {
					existing.model = rec.model;
					existing.date = rec.date;
					shownCost.set(key, rec.cost);
				}
				if (rec.timestamp > existing.timestamp) existing.timestamp = rec.timestamp;
			}
		}
	}
	return map;
}

export type ClaudeFamily = 'opus' | 'sonnet' | 'haiku' | 'fable' | 'mythos';

/**
 * Family and version of a Claude model id: "claude-opus-5-6[1m]" is opus 5.6,
 * "claude-sonnet-4-5-20250929" sonnet 4.5. A version part has one or two
 * digits; a date suffix ends it. Null for any other id.
 */
export function claudeModel(model: string): { family: ClaudeFamily; version: number[] } | null {
	const match = /^claude-(opus|sonnet|haiku|fable|mythos)((?:-\d{1,2}(?!\d))*)/.exec(model.trim().toLowerCase());
	if (!match) return null;
	return { family: match[1] as ClaudeFamily, version: match[2].split('-').filter(Boolean).map(Number) };
}

/** Pretty-name for a raw model id: "Opus 5.6". */
export function modelDisplayName(model: string): string {
	const claude = claudeModel(model);
	if (claude) {
		const family = claude.family[0].toUpperCase() + claude.family.slice(1);
		return claude.version.length > 0 ? `${family} ${claude.version.join('.')}` : family;
	}
	if (model === '<synthetic>' || model === 'unknown') return '—';
	return model;
}

/**
 * How many newer versions of its Claude family are among `models`: 0 for the
 * newest, and for every model that is not a Claude model.
 */
export function modelVersionRank(model: string, models: Iterable<string>): number {
	const claude = claudeModel(model);
	if (!claude) return 0;
	const newer = new Set<string>();
	for (const other of models) {
		const candidate = claudeModel(other);
		if (candidate?.family !== claude.family) continue;
		if (compareVersions(candidate.version, claude.version) > 0) newer.add(candidate.version.join('.'));
	}
	return newer.size;
}

function compareVersions(a: number[], b: number[]): number {
	for (let i = 0; i < Math.max(a.length, b.length); i++) {
		const difference = (a[i] ?? 0) - (b[i] ?? 0);
		if (difference !== 0) return difference;
	}
	return 0;
}
