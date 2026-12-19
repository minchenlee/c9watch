import type { Transport } from './transport';
import { getDemoSessions, getDemoHistoryEntries, getDemoCostData, demoConversations, getDemoAwayActivity, getDemoSessionActivity, getDemoDiagnostics, getDemoLocalIndexStatus, previewDemoLocalIndexRetention, setDemoLocalIndexRetention, clearDemoLocalIndex } from '../demo/data';
import { getDemoReviewQueue, markDemoReviewed, markDemoManyReviewed, getDemoReviewActivity, getDemoReviewConversation, getDemoReviewChanges } from './demo/review';
import { getDemoFlagRules, saveDemoFlagRules } from './demo/flag-rules';
import { demoSubscriptionUsage } from '../subscription-usage';
export const demoTransport: Transport = {
    async request(method, p) {
        switch (method) {
            case 'session.views': return { sessions: getDemoSessions() };
            case 'diag.detection': return getDemoDiagnostics();
            case 'conversation.get': return getDemoReviewConversation(p.sessionId) ?? demoConversations[p.sessionId] ?? { sessionId: p.sessionId, messages: [] };
            case 'session.away': return { activity: getDemoAwayActivity(p.requests) };
            case 'session.activity': return getDemoSessionActivity(p.sessionId, p.provider) ?? getDemoReviewActivity(p.sessionId, p.provider);
            case 'review.queue': return getDemoReviewQueue();
            case 'review.mark': return markDemoReviewed(p.sessionId, p.provider, p.reviewed);
            case 'review.markMany': return markDemoManyReviewed(p.sessions);
            case 'review.changes': return getDemoReviewChanges(p.sessionId);
            case 'review.flagRules': return getDemoFlagRules();
            case 'review.saveFlagRules': return saveDemoFlagRules(p.config);
            case 'open.editor': return 'demo';
            case 'open.diff': return 'demo';
            case 'git.diffTool': return 'kaleidoscope';
            case 'history.list': return { entries: getDemoHistoryEntries() };
            case 'history.search': return { hits: [] };
            case 'cost.get': return getDemoCostData();
            case 'memory.list': return { projects: [] };
            case 'index.status': return getDemoLocalIndexStatus();
            case 'index.preview': return previewDemoLocalIndexRetention(p.days);
            case 'index.retention': return setDemoLocalIndexRetention(p.days, p.confirm, p.expectedDigest);
            case 'index.clear': return clearDemoLocalIndex(p.confirm);
            case 'usage.subscriptions': return { usage: demoSubscriptionUsage() };
            case 'subagent.list': return { subagents: {} };
            case 'session.tasks': return { tasks: [] };
            default: return null;
        }
    }
};
