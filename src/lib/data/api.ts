import type { ReviewQueue, SessionReview, SessionChanges, Session, Conversation, AwayActivity, SessionActivity, AwayRequest, HistoryEntry, DeepSearchHit, CostData, ProjectMemory, SessionProvider, DetectionDiagnostics, HarnessDoctorReport, DangerConfig, DangerSettings } from '../types';
import { request, transport } from './client';
import { CapabilityDisabledError } from '../ws';
import { sessionKeyOf } from '../provider';
import { isDemoMode } from '../demo/mode';
import { useWebSocket } from '../ws';
import { get } from 'svelte/store';
import { localCommand } from './platform';
import { openLegacySession } from './ws-legacy';
import type { GoneActivity, LocalIndexStatus, RetentionChange, RetentionPreview } from '../local-index-utils';
export { CapabilityDisabledError } from '../ws';
export { getServerInfo, createPairingCode, forgetPairedClients, getRemoteAccess, setRemoteAccess, revealInFileManager, getDebugLogs } from './platform';
export type { ServerInfo, PairingCode, RemoteAccess } from './platform';

export async function getSessions(): Promise<Session[]> {
    return (await request('session.views')).sessions;
}
export async function getDetectionDiagnostics(): Promise<DetectionDiagnostics | null> {
    return request('diag.detection');
}
/** `c9watch doctor` of the desktop, or `null` where this data source has
 * none (remote clients, demo). The desktop keeps the report for a few hours;
 * `refresh` runs the checks again. */
export async function getHarnessDoctor(refresh = false): Promise<HarnessDoctorReport | null> {
    return (await request('diag.harness', { refresh })) ?? null;
}
export interface ConversationProgress { sessionId: string; provider?: SessionProvider; bytesRead: number; bytesTotal: number }
const progressListeners = new Set<(p: ConversationProgress) => void>();
/** How far each `getConversation` read has got. Returns the unsubscribe. */
export function onConversationProgress(listener: (p: ConversationProgress) => void): () => void {
    progressListeners.add(listener);
    return () => progressListeners.delete(listener);
}
export async function getConversation(sessionId: string, provider?: SessionProvider, includeTools = false): Promise<Conversation> {
    const onProgress = ({ bytesRead, bytesTotal }: { bytesRead: number; bytesTotal: number }) => {
        for (const listener of progressListeners) listener({ sessionId, provider, bytesRead, bytesTotal });
    };
    const conversation = await transport().request('conversation.get', { sessionId, provider, includeTools }, { onProgress });
    return { sessionId, provider: conversation.provider ?? provider, messages: conversation.messages };
}
export async function getAwayActivity(requests: AwayRequest[]): Promise<Record<string, AwayActivity>> {
    return requests.length ? (await request('session.away', { requests })).activity : {};
}
/** Activity timeline of one session, or `null` where this data source has
 * none (remote clients, most demo sessions). Rejects when the desktop cannot
 * read the session's records. */
export async function getSessionActivity(sessionId: string, provider: SessionProvider): Promise<SessionActivity | null> {
    return (await request('session.activity', { sessionId, provider })) ?? null;
}
/** The REVIEW tab's queue, or `null` where this data source has none
 * (remote clients). */
export async function getReviewQueue(sinceHours = 24): Promise<ReviewQueue | null> {
    return (await request('review.queue', { sinceHours })) ?? null;
}
/** Marks a session reviewed (or takes the mark off), as of the card the
 *  person saw (`endedAt`); returns its card. */
export async function markSessionReviewed(sessionId: string, provider: SessionProvider, reviewed: boolean, endedAt?: string): Promise<SessionReview | null> {
    return (await request('review.mark', { sessionId, provider, reviewed, endedAt: endedAt ?? null })) ?? null;
}
/** Marks several sessions reviewed, each as of the card the person saw;
 *  returns how many were marked (`null` where review is not available). */
export async function markSessionsReviewed(sessions: Array<{ sessionId: string; provider: SessionProvider; endedAt?: string }>): Promise<number | null> {
    return (await request('review.markMany', { sessions })) ?? null;
}
/** What a session changed in its repository against `base` (a commit id)
 *  or the commit before it; `null` where this data source has none. */
export async function getSessionChanges(sessionId: string, provider: SessionProvider, base?: string | null): Promise<SessionChanges | null> {
    return (await request('review.changes', { sessionId, provider, base: base ?? null })) ?? null;
}
export type EditorChoice = { kind: 'auto' | 'system' | 'vsCode' | 'cursor' | 'zed' } | { kind: 'custom'; command: string };
export type DiffToolChoice = { kind: 'git' | 'vsCode' | 'cursor' | 'zed' } | { kind: 'custom'; command: string };
/** Opens a file at a line in the person's editor; returns the editor's
 *  name, or `null` where this data source cannot open files. */
export async function openInEditor(path: string, line: number | null, editor: EditorChoice, pid?: number | null): Promise<string | null> {
    return (await request('open.editor', { path, line, editor, pid: pid ?? null })) ?? null;
}
/** Opens the diff of `paths` (relative to `root`) against `base` in the
 *  person's diff tool; returns the tool's name, or `null` where not available. */
export async function openDiffTool(root: string, base: string, paths: string[], tool: DiffToolChoice): Promise<string | null> {
    return (await request('open.diff', { root, base, paths, tool })) ?? null;
}
/** The review card's danger rules, or `null` where this data source has none. */
export async function getReviewFlagRules(): Promise<DangerSettings | null> {
    return (await request('review.flagRules')) ?? null;
}
/** Saves the person's danger rules; a bad pattern throws and nothing is saved. */
export async function saveReviewFlagRules(config: DangerConfig): Promise<DangerSettings | null> {
    return (await request('review.saveFlagRules', { config })) ?? null;
}
/** The diff tool git is set to use (`diff.tool`), if any. */
export async function getGitDiffTool(root?: string | null): Promise<string | null> {
    return (await request('git.diffTool', { root: root ?? null })) ?? null;
}
export async function stopSession(session: Session): Promise<void> {
    await request('session.stop', { sessionKey: sessionKeyOf(session), pid: session.pid });
}
export async function openSession(session: Session): Promise<void> {
    if (get(isDemoMode)) return;
    if (useWebSocket()) return openLegacySession(sessionKeyOf(session), session.pid);
    await localCommand('open_session', { pid: session.pid, projectPath: session.projectPath });
}
export async function renameSession(sessionId: string, newName: string, provider?: SessionProvider): Promise<void> {
    await request('session.rename', { sessionId, newName, provider });
}
export async function getSessionHistory(): Promise<HistoryEntry[]> {
    return (await request('history.list')).entries;
}
export async function deepSearchSessions(query: string, caseSensitive = false, wholeWord = false): Promise<DeepSearchHit[]> {
    return (await request('history.search', { query, caseSensitive, wholeWord })).hits;
}
export async function getCostData(): Promise<CostData | null> { return request('cost.get'); }
export async function getMemoryFiles(): Promise<ProjectMemory[]> {
    return (await request('memory.list')).projects;
}
export async function getSubscriptionUsage(): Promise<import('../subscription-usage').SubscriptionUsage[]> {
    return (await request('usage.subscriptions')).usage;
}
export async function getSubagents<T>(sessionIds: string[]): Promise<Record<string, T[]>> {
    return (await request('subagent.list', { sessionIds })).subagents;
}
export async function getSubagentTranscript<T>(parentSessionId: string, subagentId: string): Promise<T> {
    return request('subagent.transcript', { parentSessionId, subagentId });
}
export async function getSessionTasks(sessionId: string): Promise<unknown[]> {
    return (await request('session.tasks', { sessionId })).tasks;
}
export async function getOpenCodeStatus<T>(): Promise<T> {
    return request('provider.opencode.status');
}
export async function connectOpenCode(url: string, username: string, password: string | null): Promise<void> {
    await request('provider.opencode.connect', { url, username, password });
}
/** The desktop's local history index, or `null` where this data source has
 * none (remote clients). */
/** What the local index kept of a History session whose transcript is
 * gone; `notKept` where this data source has no index. */
export async function getGoneSessionActivity(sessionId: string, provider: SessionProvider): Promise<GoneActivity> {
    return (await request('index.goneActivity', { sessionId, provider })) ?? { state: 'notKept' };
}
export async function getLocalIndexStatus(): Promise<LocalIndexStatus | null> {
    return (await request('index.status')) ?? null;
}
/** What a retention of `days` would remove now. Reads only. */
export async function previewLocalIndexRetention(days: number | null): Promise<RetentionPreview> {
    return request('index.preview', { days });
}
/** `days`: `null` keeps everything forever. `expected` is what the user
 * confirmed (nothing for a change the preview found harmless); the desktop
 * refuses a non-zero one unless `confirm` is true, and changes nothing
 * (`applied: false`, new counts) when more would go now. */
export async function setLocalIndexRetention(days: number | null, expected: RetentionPreview, confirm: boolean): Promise<RetentionChange> {
    return request('index.retention', { days, confirm, expectedDigest: expected.digest });
}
/** Empties the index. The desktop refuses unless `confirm` is true. */
export async function clearLocalIndex(confirm: boolean): Promise<LocalIndexStatus> {
    return request('index.clear', { confirm });
}
/** Native-only actions keep their explicit command map. */
export const dataCommand = localCommand;
