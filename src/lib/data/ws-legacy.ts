/** Remote (browser) data source: the desktop app's WebSocket server. */
import { wsClient } from '../ws';
import type { Transport } from './transport';
export const legacyTransport: Transport = {
    async request(method, p) {
        switch (method) {
            case 'session.views': return { sessions: await wsClient.request('getSessions') };
            case 'session.away': return { activity: await wsClient.request('getAwayActivity', { requests: p.requests }) };
            case 'conversation.get': return wsClient.request('getConversation', { sessionId: p.sessionId, provider: p.provider, includeTools: p.includeTools });
            case 'session.stop': return wsClient.request('session.stop', { addr: p.sessionKey, pid: p.pid });
            case 'session.rename': return wsClient.request('renameSession', { sessionId: p.sessionId, newName: p.newName, provider: p.provider });
            case 'usage.subscriptions': return { usage: await wsClient.request('getSubscriptionUsage') };
            case 'history.list': return { entries: [] };
            case 'history.search': return { hits: [] };
            case 'memory.list': return { projects: [] };
            case 'diag.detection': case 'diag.harness': case 'cost.get': return null;
            // The activity timeline is not served to remote clients.
            case 'session.activity': return null;
            // So is the review card: it quotes the conversation.
            case 'review.queue': case 'review.mark': case 'review.markMany': case 'review.changes': case 'review.flagRules': case 'review.saveFlagRules': return null;
            // Files and diffs open on the desktop only.
            case 'open.editor': case 'open.diff': case 'git.diffTool': return null;
            // The local index is the desktop's own: status only, and none.
            case 'index.status': return null;
            case 'subagent.list': return { subagents: {} };
            case 'session.tasks': return { tasks: [] };
            default: throw new Error(`${method} is unavailable over legacy WebSocket`);
        }
    }
};
export async function openLegacySession(addr: string, pid: number) {
    await wsClient.request('openSession', { addr, pid });
}
