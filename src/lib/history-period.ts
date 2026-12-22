export type HistoryPeriod = 'any' | 'today' | '7d' | '30d';

/** `phrase` completes "Nothing matches … ". */
export const HISTORY_PERIODS: { id: HistoryPeriod; label: string; phrase: string }[] = [
	{ id: 'any', label: 'ANY TIME', phrase: '' },
	{ id: 'today', label: 'TODAY', phrase: 'today' },
	{ id: '7d', label: '7 DAYS', phrase: 'in the last 7 days' },
	{ id: '30d', label: '30 DAYS', phrase: 'in the last 30 days' }
];

/** First instant of a period, counted in whole local days with today as the last. */
export function periodStart(period: HistoryPeriod, now = new Date()): number {
	if (period === 'any') return -Infinity;
	const days = period === 'today' ? 0 : period === '7d' ? 6 : 29;
	return new Date(now.getFullYear(), now.getMonth(), now.getDate() - days).getTime();
}
