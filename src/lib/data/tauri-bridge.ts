/** Desktop data source: each method is one Tauri command. */
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { Transport } from './transport';

export const tauriTransport: Transport = {
    async request(method, p, options) {
        switch (method) {
            case 'session.views': return { sessions: await invoke('get_sessions') };
            case 'diag.detection': return invoke('get_detection_diagnostics');
            case 'diag.harness': return invoke('get_harness_doctor', { refresh: p.refresh });
            case 'conversation.get': {
                const onProgress = options?.onProgress;
                const unlisten = onProgress && await listen<any>('conversation-progress', e => {
                    if (e.payload?.sessionId === p.sessionId) onProgress({ bytesRead: e.payload.bytesRead, bytesTotal: e.payload.bytesTotal });
                });
                try { return await invoke('get_conversation', { sessionId: p.sessionId, provider: p.provider, includeTools: p.includeTools }); }
                finally { unlisten?.(); }
            }
            case 'session.away': return { activity: await invoke('get_away_activity', { requests: p.requests }) };
            case 'session.activity': return invoke('get_session_activity', { sessionId: p.sessionId, provider: p.provider });
            case 'review.queue': return invoke('get_review_queue', { sinceHours: p.sinceHours });
            case 'review.mark': return invoke('mark_session_reviewed', { sessionId: p.sessionId, provider: p.provider, reviewed: p.reviewed, endedAt: p.endedAt });
            case 'review.markMany': return invoke('mark_sessions_reviewed', { sessions: p.sessions });
            case 'review.flagRules': return invoke('get_review_flag_rules');
            case 'review.saveFlagRules': return invoke('set_review_flag_rules', { config: p.config });
            case 'review.changes': return invoke('get_session_changes', { sessionId: p.sessionId, provider: p.provider, base: p.base });
            case 'open.editor': return invoke('open_in_editor', { path: p.path, line: p.line, editor: p.editor, pid: p.pid });
            case 'open.diff': return invoke('open_diff_tool', { root: p.root, base: p.base, paths: p.paths, tool: p.tool });
            case 'git.diffTool': return invoke('get_git_diff_tool', { root: p.root });
            case 'session.stop': return invoke('stop_session', { sessionKey: p.sessionKey, pid: p.pid });
            case 'session.rename': return invoke('rename_session', { sessionId: p.sessionId, newName: p.newName, provider: p.provider });
            case 'history.list': return { entries: await invoke('get_session_history') };
            case 'history.search': return { hits: await invoke('deep_search_sessions', { query: p.query, caseSensitive: p.caseSensitive, wholeWord: p.wholeWord }) };
            case 'cost.get': return invoke('get_cost_data');
            case 'memory.list': return { projects: await invoke('get_memory_files') };
            case 'subagent.list': return { subagents: await invoke('get_subagents', { sessionIds: p.sessionIds }) };
            case 'subagent.transcript': return invoke('get_subagent_transcript', { parentSessionId: p.parentSessionId, subagentId: p.subagentId });
            case 'session.tasks': return { tasks: await invoke('get_session_tasks', { sessionId: p.sessionId }) };
            case 'usage.subscriptions': return { usage: await invoke('get_subscription_usage') };
            case 'provider.opencode.status': return invoke('opencode_connection_status');
            case 'index.status': return invoke('get_local_index_status');
            case 'index.goneActivity': return invoke('get_gone_session_activity', { sessionId: p.sessionId, provider: p.provider });
            case 'index.preview': return invoke('preview_local_index_retention', { days: p.days });
            case 'index.retention': return invoke('set_local_index_retention', { days: p.days, confirm: p.confirm, expectedDigest: p.expectedDigest });
            case 'index.clear': return invoke('clear_local_index', { confirm: p.confirm });
            case 'provider.opencode.connect': return invoke('opencode_connect', { url: p.url, username: p.username, password: p.password });
            default: throw new Error(`Unknown data method: ${method}`);
        }
    }
};

/** Snapshot events from the backend polling loop, emitted on change. */
export const listenSessions = (cb: (payload: any) => void) => listen('sessions-updated', e => cb(e.payload));
export const listenDiagnostics = (cb: (payload: any) => void) => listen('diagnostic-update', e => cb(e.payload));
