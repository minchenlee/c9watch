import { SessionStatus } from '$lib/types';
import type { WaitingFor } from '$lib/types';
import type { SubagentInfo } from '$lib/stores/subagents';

/** True for the pending-tool names that mean the agent is asking the user a question (`ask` is oh-my-pi's tool, `ask_question` Antigravity CLI's). */
export function isQuestionTool(name: string | null | undefined): boolean {
	return name === 'Question' || name === 'AskUserQuestion' || name === 'ask' || name === 'ask_question';
}

export function getSessionStatusColor(status: SessionStatus): string {
	switch (status) {
		case SessionStatus.Working:
			return 'var(--status-working)';
		case SessionStatus.NeedsAttention:
			return 'var(--status-permission)';
		case SessionStatus.WaitingForInput:
			return 'var(--status-input)';
		case SessionStatus.Connecting:
			return 'var(--status-working)';
		default:
			return 'var(--status-working)';
	}
}

export function getSessionStatusLabel(status: SessionStatus, pendingToolName?: string | null): string {
	switch (status) {
		case SessionStatus.Working:
			return 'Working';
		case SessionStatus.NeedsAttention:
			if (isQuestionTool(pendingToolName)) {
				return 'Waiting for Response';
			}
			return 'Approval Required';
		case SessionStatus.WaitingForInput:
			return 'Ready';
		case SessionStatus.Connecting:
			return 'Connecting';
		default:
			return 'Unknown';
	}
}

/** One word that fits a fixed-width chip in the dense view. */
export function getSessionStatusShortLabel(
	status: SessionStatus,
	waitingFor?: WaitingFor | null,
	pendingToolName?: string | null
): string {
	switch (waitingFor?.kind) {
		case 'approval': return 'APPROVE';
		case 'question': return 'QUESTION';
		case 'attention': return 'ATTN';
		case 'input': return 'IDLE';
	}
	switch (status) {
		case SessionStatus.Working: return 'WORKING';
		case SessionStatus.NeedsAttention:
			return pendingToolName === 'Question' || pendingToolName === 'AskUserQuestion'
				? 'QUESTION'
				: 'APPROVE';
		case SessionStatus.WaitingForInput: return 'IDLE';
		case SessionStatus.Connecting: return 'STARTING';
		default: return 'UNKNOWN';
	}
}

/** A status colour as small text: the working purple uses its lighter, readable step. */
export function statusTextColor(color: string): string {
	return color === 'var(--status-working)' ? 'var(--status-working-text)' : color;
}

export function getSubagentStatusColor(status: SubagentInfo['status']): string {
	return status === 'running' ? 'var(--status-working)' : 'var(--text-muted)';
}

export function getSubagentStatusLabel(status: SubagentInfo['status']): string {
	return status === 'running' ? 'Running' : 'Completed';
}

/** The dashboard groups a session falls into: three by status, and
 * `unknown` for a status c9watch cannot tell (roadmap M2). */
export type StatusBucket = 'attention' | 'idle' | 'working' | 'unknown';

/** Bucket order and labels, as the monitor grid shows them. */
export const STATUS_BUCKETS: ReadonlyArray<{ id: StatusBucket; label: string }> = [
	{ id: 'attention', label: 'Needs Attention' },
	{ id: 'idle', label: 'Idle' },
	{ id: 'working', label: 'Working' }
];

/** The group of sessions whose status c9watch cannot tell. Shown last, and
 * only while there is at least one such session. */
export const UNKNOWN_BUCKET: { id: StatusBucket; label: string } = { id: 'unknown', label: 'Unknown' };

/** The groups the Monitor shows: the Unknown group only when needed, so a
 * Monitor without uncertain sessions looks as before. */
export function monitorBuckets(anyUncertain: boolean): ReadonlyArray<{ id: StatusBucket; label: string }> {
	return anyUncertain ? [...STATUS_BUCKETS, UNKNOWN_BUCKET] : STATUS_BUCKETS;
}

/** Bucket of a session: `unknown` when its status is uncertain, else by
 * status. Unknown statuses return null and are not shown. */
export function sessionBucket(session: { status: SessionStatus; statusCertainty?: string }): StatusBucket | null {
	return session.statusCertainty === 'uncertain' ? 'unknown' : statusBucket(session.status);
}

/** Bucket for a session status. Unknown statuses return null and are not shown. */
export function statusBucket(status: SessionStatus): StatusBucket | null {
	switch (status) {
		case SessionStatus.NeedsAttention:
			return 'attention';
		case SessionStatus.WaitingForInput:
			return 'idle';
		case SessionStatus.Working:
		case SessionStatus.Connecting:
			return 'working';
		default:
			return null;
	}
}

/** Per-bucket counts in the shape StatusBar and the popover read. An
 * uncertain session counts as `unknown`, never as working. */
export function countStatusBuckets(sessions: ReadonlyArray<{ status: SessionStatus; statusCertainty?: string }>): {
	working: number;
	permission: number;
	input: number;
	unknown: number;
} {
	const counts = { working: 0, permission: 0, input: 0, unknown: 0 };
	for (const session of sessions) {
		switch (sessionBucket(session)) {
			case 'unknown':
				counts.unknown++;
				break;
			case 'working':
				counts.working++;
				break;
			case 'attention':
				counts.permission++;
				break;
			case 'idle':
				counts.input++;
				break;
		}
	}
	return counts;
}
