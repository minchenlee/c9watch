/**
 * Extra live sessions for the Monitor tree view (roadmap M12), served only
 * with the `tree` option. Synthetic, like every fixture here: an agent-team
 * teammate of the "Dashboard table perf" session (which also has the two
 * subagents of `subagents`), a Codex thread spawned by the Codex session,
 * and two `claude -p` runs: one a Bash command of the "web-app" session
 * started, one the Codex session started (`launchedBy`).
 */
import type { Session } from '../../../../src/lib/types';
import { FIXED_NOW, longSessionId, sessions } from './index';

const MIN = 60_000;
const iso = (minutesAgo: number) => new Date(FIXED_NOW - minutesAgo * MIN).toISOString();
const lead = sessions[1];
const codexRoot = sessions[6];
const webApp = sessions[0];

export const treeSessions: Session[] = [
	{
		...lead,
		id: '0b6c1f0e-1111-4a2b-9c3d-000000000008',
		pid: 41008,
		customTitle: null,
		officialName: 'perf-reviewer',
		firstPrompt: 'Review the table changes for regressions',
		messageCount: 9,
		modified: iso(1),
		startedAtMs: FIXED_NOW - 6 * MIN,
		status: 'Working' as Session['status'],
		latestMessage: 'Reading VirtualizedTable.tsx',
		agentNickname: 'perf-reviewer',
		teammate: { agentName: 'perf-reviewer', teamName: 'session-0b6c1f0e', leadSessionId: longSessionId },
		canOpen: false,
		canStop: false,
		canRename: false
	},
	{
		...codexRoot,
		id: 'codex-thread-0009',
		pid: 41009,
		codexTitle: null,
		firstPrompt: 'Check the wizard copy against the style guide',
		messageCount: 4,
		modified: iso(2),
		startedAtMs: FIXED_NOW - 4 * MIN,
		status: 'WaitingForInput' as Session['status'],
		latestMessage: 'The copy follows the style guide.',
		agentKind: 'subagent',
		parentThreadId: codexRoot.id,
		rootSessionId: codexRoot.id,
		agentNickname: 'style-checker',
		officialName: 'style-checker',
		agentRole: 'explorer'
	}
,
	{
		...webApp,
		id: '7d2e9a41-2222-4c1b-8e0f-000000000010',
		pid: 41010,
		customTitle: null,
		summary: null,
		aiTitle: 'Summarize the failing test output',
		lastAssistantMessage: undefined,
		pendingToolName: null,
		waitingFor: undefined,
		firstPrompt: 'Summarize the failing test output in two sentences',
		messageCount: 2,
		modified: iso(1),
		startedAtMs: FIXED_NOW - 1 * MIN,
		status: 'Working' as Session['status'],
		latestMessage: 'Reading test-output.log',
		entrypoint: 'sdk-cli',
		launchedBy: { provider: 'claudeCode', sessionId: webApp.id },
		canOpen: false,
		canRename: false
	},
	{
		...webApp,
		id: '7d2e9a41-2222-4c1b-8e0f-000000000011',
		pid: 41011,
		customTitle: null,
		summary: null,
		aiTitle: 'Rewrite the init wizard prompts',
		lastAssistantMessage: undefined,
		pendingToolName: null,
		waitingFor: undefined,
		sessionName: 'cli-tools',
		projectPath: codexRoot.projectPath,
		gitBranch: codexRoot.gitBranch,
		firstPrompt: 'Rewrite the init wizard prompts in plain words',
		messageCount: 6,
		modified: iso(2),
		startedAtMs: FIXED_NOW - 3 * MIN,
		status: 'WaitingForInput' as Session['status'],
		latestMessage: 'Rewrote 4 of the 5 prompts.',
		entrypoint: 'sdk-cli',
		launchedBy: { provider: 'codex', sessionId: codexRoot.id },
		canOpen: false,
		canRename: false
	}
];
