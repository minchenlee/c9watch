export function formatTimeSince(isoTimestamp: string): string {
	const now = Date.now();
	const then = new Date(isoTimestamp).getTime();
	const diffMins = Math.floor((now - then) / 60000);
	const diffHours = Math.floor((now - then) / 3600000);
	const diffDays = Math.floor((now - then) / 86400000);
	if (diffMins < 1) return 'now';
	if (diffMins < 60) return `${diffMins}m`;
	if (diffHours < 24) return `${diffHours}h`;
	return `${diffDays}d`;
}

export function formatDurationMs(ms: number | null | undefined): string {
	if (ms == null || !isFinite(ms)) return '';
	// Round to the unit shown before splitting, so a value just under a
	// boundary reads as the next unit ("1m 0s"), never "60.0s" or "1m 60s".
	if (Math.round(ms) < 1000) return `${Math.round(ms)}ms`;
	const tenths = Math.round(ms / 100);
	if (tenths < 600) return `${(tenths / 10).toFixed(1)}s`;
	const seconds = Math.round(ms / 1000);
	return `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
}

/**
 * Clock time of a message, as the conversation view shows it (`03:07 PM`).
 * The activity panel uses the same text for its times.
 */
export function formatMessageTime(isoTimestamp: string): string {
	const date = new Date(isoTimestamp);
	return date.toLocaleTimeString('en-US', {
		hour: '2-digit',
		minute: '2-digit'
	});
}
