import type { Session } from './types';
import { matchesQuery } from './text-search';
import { projectKey, projectLabel } from './project-group';
import { providerFilterLabel, providerOf } from './provider';
import { sessionDisplayTitle } from './session-utils';
import { pendingRequest } from './pending-request';

/** True when the Monitor's find box shows this session. */
export function sessionMatches(session: Session, query: string): boolean {
	if (!query.trim()) return true;
	const provider = providerOf(session);
	return matchesQuery(
		[
			sessionDisplayTitle(session),
			session.sessionName,
			projectLabel(projectKey(session)),
			session.gitBranch,
			session.worktree,
			session.firstPrompt,
			session.lastAssistantMessage,
			session.latestMessage,
			pendingRequest(session)?.line,
			session.model,
			provider === 'reported' ? session.reportedSource : providerFilterLabel(provider),
			session.id
		],
		query
	);
}
