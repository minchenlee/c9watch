/**
 * Made-up data for the README and website screenshots. No real session, path
 * or person. Times count back from `Date.now()`, which `shots.mjs` fixes.
 */
import { toolResultRow, toolUseRow } from '../../../src/lib/data/demo/tool-rows';
import type {
	AwayActivity,
	Conversation,
	CostData,
	HistoryEntry,
	Message,
	ProjectMemory,
	Session,
	SessionActivity,
	SessionCostRecord,
	Task,
	ToolKind
} from '../../../src/lib/types';
import type { SubagentInfo } from '../../../src/lib/stores/subagents';
import type { SubscriptionUsage } from '../../../src/lib/subscription-usage';

const NOW = Date.now();
const MIN = 60_000;
const HOME = '/Users/demo/code';
const ms = (minutesAgo: number) => NOW - minutesAgo * MIN;
const iso = (minutesAgo: number) => new Date(ms(minutesAgo)).toISOString();

// ── Live sessions ──────────────────────────────────────────────────────

const base = {
	customTitle: null,
	summary: null,
	sourceHealth: 'fresh',
	provider: 'claudeCode',
	surface: 'claudeCode',
	agentKind: 'root',
	kind: 'interactive',
	entrypoint: 'cli',
	openTarget: 'terminal',
	canOpen: true,
	canStop: true,
	canRename: true,
	pendingToolName: null
} as const;
const readOnly = { entrypoint: null, openTarget: undefined, canOpen: false, canStop: false, canRename: false } as const;

function session(
	id: string,
	project: string,
	title: string,
	branch: string,
	status: string,
	messageCount: number,
	modifiedAgo: number,
	startedAgo: number,
	more: Partial<Session>
): Session {
	const text = more.latestMessage ?? '';
	return {
		...base,
		id,
		pid: 41000 + messageCount,
		sessionName: project,
		projectPath: `${HOME}/${project}`,
		gitBranch: branch,
		firstPrompt: title,
		aiTitle: title,
		messageCount,
		modified: iso(modifiedAgo),
		startedAtMs: ms(startedAgo),
		status: status as Session['status'],
		latestMessage: text,
		lastAssistantMessage: text,
		...(status === 'WaitingForInput' ? { waitingFor: { kind: 'input' as const } } : {}),
		...more
	} as Session;
}

const OAUTH = 'site-oauth';
const TABLE = 'site-table';
const LIMITER = 'site-limiter';

export const sessions: Session[] = [
	session(OAUTH, 'web-app', 'OAuth login with Google and GitHub', 'feat/oauth', 'NeedsAttention', 42, 2, 48, {
		latestMessage: 'Both providers are wired. Next I install the passport strategies.',
		pendingToolName: 'Bash',
		pendingToolInput: { command: 'npm install passport-google-oauth20 passport-github2', description: 'Install the passport strategies' },
		waitingFor: { kind: 'approval', tool: 'Bash' }
	}),
	session(TABLE, 'web-app', 'Fix the slow dashboard table', 'fix/table-perf', 'Working', 118, 0, 95, {
		latestMessage: 'The rows re-render on every keystroke. Memoizing Row next.'
	}),
	session(LIMITER, 'api-server', 'Rate limiter for the public API', 'feat/rate-limit', 'NeedsAttention', 27, 4, 30, {
		latestMessage: 'Both backends work. Redis survives restarts; memory is faster.',
		pendingToolName: 'AskUserQuestion',
		pendingToolInput: {
			questions: [
				{
					header: 'Backend',
					question: 'Should the rate limiter use Redis or the in-memory store?',
					multiSelect: false,
					options: [
						{ label: 'Redis', description: 'Survives restarts and is shared by every instance.' },
						{ label: 'In-memory', description: 'Nothing to run. Limits reset on restart.' }
					]
				}
			]
		},
		waitingFor: { kind: 'question' }
	}),
	session('site-webhooks', 'api-server', 'Webhook renewal tests', 'test/webhooks', 'WaitingForInput', 64, 9, 120, {
		latestMessage: 'All 23 webhook tests pass. Coverage is at 94%.'
	}),
	session('site-queue', 'api-server', 'Move the mailer to the job queue', 'feat/mail-queue', 'Working', 33, 1, 22, {
		...readOnly,
		provider: 'codex',
		surface: 'cli',
		aiTitle: null,
		codexTitle: 'Move the mailer to the job queue',
		latestMessage: 'Reading src/jobs/mailer.ts'
	}),
	session('site-result', 'cli-tools', 'Typed errors in every command', 'refactor/result', 'WaitingForInput', 203, 26, 240, {
		latestMessage: 'All 14 command handlers return a Result now. Tests pass.'
	}),
	session('site-wizard', 'cli-tools', 'Review the init wizard copy', 'feat/init-wizard', 'Working', 12, 1, 20, {
		...readOnly,
		provider: 'opencode',
		surface: 'unknown' as Session['surface'],
		latestMessage: 'Reading src/commands/init.ts'
	}),
	session('site-docs', 'docs-site', 'Rewrite the quick start', 'docs/quick-start', 'WaitingForInput', 18, 14, 41, {
		...readOnly,
		provider: 'pi',
		surface: 'pi' as Session['surface'],
		latestMessage: 'The quick start is down to three steps. Want me to add screenshots?'
	})
];

const BUSY = [
	['infra', 'Cache the Docker layers', 'ci/docker-cache', 'Working', 'Comparing the last ten runs', 'claudeCode'],
	['infra', 'Rotate the staging certificates', 'main', 'WaitingForInput', 'Both certificates are in place. The old ones expire on Friday.', 'claudeCode'],
	['docs-site', 'Fix the broken links', 'fix/links', 'Working', 'Checking 212 links in the API reference', 'codex'],
	['web-app', 'Make the table header sticky', 'feat/sticky-header', 'WaitingForInput', 'The header stays in place in Safari and Chrome.', 'codex'],
	['web-app', 'Retry uploads when offline', 'feat/upload-retry', 'Working', 'Running the upload tests', 'claudeCode'],
	['cli-tools', 'Shell completions', 'feat/completions', 'Working', 'Writing the fish completions', 'pi'],
	['mobile', 'Offline mode for the inbox', 'feat/offline', 'Working', 'Reading src/sync/queue.ts', 'claudeCode'],
	['mobile', 'Crash on Android 14', 'fix/android-14', 'WaitingForInput', 'Found it: the receiver needs an export flag. The fix is one line.', 'claudeCode'],
	['mobile', 'Smaller app download', 'chore/size', 'Working', 'Measuring the bundle without the old fonts', 'opencode']
] as const;
/** A busier machine, for the Dense view. */
export const manySessions: Session[] = [
	...sessions,
	...BUSY.map(([project, title, branch, status, latestMessage, provider], i) =>
		session(`site-busy-${i}`, project, title, branch, status, 14 + i * 9, 1 + i, 25 + i * 17, {
			...(provider === 'claudeCode' ? {} : readOnly),
			provider,
			latestMessage
		})
	)
];

export const away: Record<string, AwayActivity> = Object.fromEntries(
	(
		[
			[OAUTH, 18, 4, 6, 2],
			[LIMITER, 9, 2, 3, 0],
			['site-webhooks', 41, 3, 12, 1],
			['site-result', 63, 14, 21, 0]
		] as const
	).map(([id, toolCalls, filesEdited, commandsRun, subagentsCompleted]) => [
		`claudeCode:${id}`,
		{ sinceMs: ms(48), toolCalls, filesEdited, commandsRun, subagentsCompleted, partial: false }
	])
);

export const subagents: Record<string, SubagentInfo[]> = {
	[`claudeCode:${OAUTH}`]: [
		{ id: 'agent-a1', agentType: 'Explore', description: 'Find the auth entry points', startedAt: iso(45), completedAt: iso(43), parentSessionId: OAUTH, status: 'completed' },
		{ id: 'agent-a2', agentType: 'general-purpose', description: 'Write tests for both providers', startedAt: iso(20), completedAt: iso(13), parentSessionId: OAUTH, status: 'completed' }
	]
};

export const tasks: Record<string, Task[]> = {
	[OAUTH]: [
		{ id: '1', subject: 'Wire the Google provider', activeForm: 'Wiring the Google provider', status: 'completed' },
		{ id: '2', subject: 'Wire the GitHub provider', activeForm: 'Wiring the GitHub provider', status: 'completed' },
		{ id: '3', subject: 'Install the passport strategies', activeForm: 'Installing the passport strategies', status: 'in_progress' },
		{ id: '4', subject: 'Keep the session after sign-in', activeForm: 'Keeping the session after sign-in', status: 'pending' }
	]
};

// ── One conversation, with the activity its tool rows match ─────────────

const P = `${HOME}/web-app`;
const events: Record<string, unknown>[] = [];
const messages: Message[] = [];
const say = (minutesAgo: number, messageType: 'User' | 'Assistant', content: string) =>
	messages.push({ timestamp: iso(minutesAgo), messageType, content });
function tool(minutesAgo: number, name: string, kind: ToolKind, input: Record<string, unknown>, output: string, seconds: number, failed = false) {
	const callId = `site-call-${messages.length}`;
	const path = typeof input.file_path === 'string' ? input.file_path : undefined;
	const command = typeof input.command === 'string' ? input.command : undefined;
	const edits = kind === 'edit' || kind === 'write';
	const row = toolUseRow(
		{ timestamp: iso(minutesAgo), content: `[${name}] ${callId} - ${JSON.stringify(input, null, 2)}`, toolUseId: callId },
		{ name, callId, input, kind, ...(command ? { command } : {}), ...(edits && path ? { paths: [path] } : {}) }
	);
	messages.push(row, toolResultRow(row, { timestamp: iso(minutesAgo), content: output, toolUseId: callId, ...(failed ? { isError: true } : {}) }));
	events.push({
		timestamp: iso(minutesAgo),
		callId,
		tool: name,
		status: failed ? 'error' : 'ok',
		durationMs: seconds * 1000,
		...(command ? { kind: 'command', command } : edits ? { kind: 'fileEdit', op: kind, path } : { kind: 'toolCall', target: path })
	});
}

events.push({ timestamp: iso(48), kind: 'prompt' });
say(48, 'User', 'Add OAuth login with Google and GitHub. Keep the current email login working.');
say(47, 'Assistant', 'I start with the auth router and the way sessions are created today.');
tool(46, 'Read', 'read', { file_path: `${P}/src/auth/router.ts` }, "     1→import { Router } from 'express';\n     2→export const authRouter = Router();", 0.2);
events.push({ timestamp: iso(45), kind: 'subagent', agentType: 'Explore', description: 'Find the auth entry points', durationMs: 2 * MIN, status: 'ok' });
tool(41, 'Write', 'write', { file_path: `${P}/src/auth/providers.ts`, content: "export const providers = {\n  google: new Google(env.GOOGLE_ID, env.GOOGLE_SECRET),\n  github: new GitHub(env.GITHUB_ID, env.GITHUB_SECRET)\n};\n" }, 'File created successfully', 0.3);
tool(38, 'Edit', 'edit', { file_path: `${P}/src/auth/router.ts`, old_string: 'export const authRouter = Router();', new_string: "export const authRouter = Router();\n\nauthRouter.get('/login/:provider', startLogin);\nauthRouter.get('/callback/:provider', finishLogin);" }, 'The file has been updated.', 0.2);
tool(31, 'Bash', 'command', { command: 'npm test -- auth', description: 'Run the auth tests' }, '✗ keeps the email login\n  Expected status 200, received 404\n\nTests  1 failed | 11 passed (12)', 38, true);
say(30, 'Assistant', 'The new `/login/:provider` route also catches `/login/email`. I put the email route first.');
tool(29, 'Edit', 'edit', { file_path: `${P}/src/auth/router.ts`, old_string: "authRouter.get('/login/:provider', startLogin);", new_string: "authRouter.post('/login/email', emailLogin);\nauthRouter.get('/login/:provider', startLogin);" }, 'The file has been updated.', 0.2);
tool(27, 'Bash', 'command', { command: 'npm test -- auth', description: 'Run the auth tests' }, 'Tests  12 passed (12)', 36);
events.push({ timestamp: iso(20), kind: 'subagent', agentType: 'general-purpose', description: 'Write tests for both providers', durationMs: 7 * MIN, status: 'ok' });
say(
	3,
	'Assistant',
	'Both providers are wired, and the email login still works:\n\n- **Google** and **GitHub** share one callback handler in `src/auth/providers.ts`.\n- A first sign-in links to an existing account when the email is verified.\n- 12 auth tests pass.\n\nNext I install the passport strategies.'
);

export const conversations: Record<string, Conversation> = {
	[OAUTH]: { sessionId: OAUTH, provider: 'claudeCode', messages }
};

export const activity: Record<string, SessionActivity> = {
	[OAUTH]: {
		schema: 1,
		sessionKey: `claudeCode:${OAUTH}`,
		sessionId: OAUTH,
		provider: 'claudeCode',
		projectPath: P,
		summary: {
			startedAt: iso(48),
			endedAt: iso(2),
			turns: 1,
			filesChanged: ['src/auth/providers.ts', 'src/auth/router.ts', 'tests/auth.google.test.ts', 'tests/auth.github.test.ts'].map((f) => `${P}/${f}`),
			fileEdits: 5,
			commands: 6,
			subagents: 2,
			waits: 1,
			waitMs: 4 * MIN,
			waitingSince: iso(2),
			activeMs: 42 * MIN,
			cost: { cost: 2.36, costAvailable: true, model: 'claude-opus-5-6', inputTokens: 61_000, cachedInputTokens: 1_900_000, cacheWriteTokens: 88_000, outputTokens: 21_000, reasoningOutputTokens: 0, totalTokens: 82_000 }
		},
		events: events.map((event, seq) => ({ seq, ...event }))
	} as unknown as SessionActivity
};

// ── History ────────────────────────────────────────────────────────────

const past: [string, string, string][] = [
	['web-app', 'claudeCode', 'Add dark mode to the settings page'],
	['api-server', 'codex', 'Fix the flaky webhook retry test'],
	['infra', 'claudeCode', 'Find out why the build is slow on CI'],
	['cli-tools', 'pi', 'Write shell completions for zsh and fish'],
	['web-app', 'cursor', 'Move the date picker to the shared components'],
	['api-server', 'claudeCode', 'Write a migration for the invoices table'],
	['docs-site', 'claudeCode', 'Draft the release notes for v2.4'],
	['api-server', 'codex', 'Return typed errors from the billing client'],
	['web-app', 'claudeCode', 'Retry uploads when the network drops'],
	['infra', 'codex', 'Cache the Docker layers between runs'],
	['cli-tools', 'claudeCode', 'Refactor the logger to structured JSON'],
	['web-app', 'claudeCode', 'Upgrade to Node 22 and fix the type errors'],
	['api-server', 'claudeCode', 'Stop sending the same invoice email twice'],
	['cli-tools', 'codex', 'Add a --json flag to every command'],
	['docs-site', 'claudeCode', 'Fix the broken links in the API reference'],
	['infra', 'claudeCode', 'Rotate the staging certificates'],
	['web-app', 'codex', 'Make the table header sticky'],
	['api-server', 'pi', 'List the endpoints with no tests'],
	['cli-tools', 'claudeCode', 'Speed up the first run of init'],
	['web-app', 'claudeCode', 'Show a toast when the session expires'],
	['docs-site', 'cursor', 'Turn the FAQ into short answers'],
	['api-server', 'claudeCode', 'Paginate the audit log'],
	['infra', 'codex', 'Move the nightly jobs to the new runner'],
	['web-app', 'claudeCode', 'Remove the unused icon set']
];

export const history: HistoryEntry[] = [
	...sessions
		.filter((s) => s.provider !== 'opencode')
		.map((s) => ({ s, at: Date.parse(s.modified) }))
		.sort((a, b) => b.at - a.at)
		.map(({ s, at }) => ({
			sessionId: s.id,
			display: s.firstPrompt,
			timestamp: at,
			project: s.projectPath,
			projectName: s.sessionName,
			customTitle: null,
			provider: s.provider,
			surface: s.surface
		})),
	...past.map(([project, provider, display], i) => {
		return {
			sessionId: `site-past-${i}`,
			display,
			timestamp: ms(190 + i * 9 * 60),
			project: `${HOME}/${project}`,
			projectName: project,
			customTitle: null,
			provider: provider as HistoryEntry['provider'],
			surface: 'cli' as HistoryEntry['surface']
		};
	})
];

/** Where a deep search for "retry" finds the word in the conversations. */
const found: [string, string][] = [
	['Webhook renewal tests', '…the second retry must carry the same idempotency key, so the renewal is booked once…'],
	['Find out why the build is slow on CI', '…npm ci fails on the first try and the retry costs four minutes on every run…'],
	['Return typed errors from the billing client', '…a 429 is worth a retry, a 402 is not, so the caller has to see which one it got…'],
	['Stop sending the same invoice email twice', '…the job queue starts a retry while the first attempt is still sending…'],
	['Move the nightly jobs to the new runner', '…I left the retry limit at 3 and moved the timeout into the job file…']
];
export const searchHits = found.flatMap(([title, snippet]) => {
	const entry = history.find((h) => h.display === title);
	return entry ? [{ sessionId: entry.sessionId, provider: entry.provider, snippet }] : [];
});

// ── Cost ───────────────────────────────────────────────────────────────

const models = [
	{ model: 'claude-opus-5-6', displayName: 'Opus 5.6', provider: 'claudeCode', share: 1 },
	{ model: 'claude-sonnet-5-6', displayName: 'Sonnet 5.6', provider: 'claudeCode', share: 0.4 },
	{ model: 'gpt-6.1-sol', displayName: 'GPT-6.1 Sol', provider: 'codex', share: 0.55 }
] as const;

function record(i: number, daysAgo: number): SessionCostRecord {
	const [project, , sessionName] = past[(i * 5) % 12];
	const m = models[[0, 2, 1, 0, 1][i % 5]];
	const cost = Math.round((1.2 + ((i * 7919) % 61) / 10) * m.share * 100) / 100;
	const input = Math.round(cost * 24_000);
	const output = Math.round(cost * 5_000);
	const time = new Date(NOW - daysAgo * 24 * 60 * MIN - (i % 7) * 35 * MIN);
	return {
		sessionId: `site-cost-${i}`,
		project: `${HOME}/${project}`,
		projectName: project,
		model: m.model,
		cost,
		costAvailable: true,
		inputTokens: input,
		cachedInputTokens: Math.floor(input / 3),
		outputTokens: output,
		reasoningOutputTokens: 0,
		timestamp: time.toISOString(),
		date: time.toISOString().slice(0, 10),
		totalTokens: input + output,
		sessionName,
		provider: m.provider,
		surface: m.provider === 'codex' ? 'cli' : 'claudeCode',
		agentKind: 'root'
	};
}

function groupBy(records: SessionCostRecord[], key: (r: SessionCostRecord) => string) {
	const groups = new Map<string, SessionCostRecord[]>();
	for (const r of records) groups.set(key(r), [...(groups.get(key(r)) ?? []), r]);
	return [...groups.entries()];
}
const sum = (records: SessionCostRecord[]) => Math.round(records.reduce((a, r) => a + r.cost, 0) * 100) / 100;
const tokens = (records: SessionCostRecord[]) => records.reduce((a, r) => a + r.totalTokens, 0);

const records: SessionCostRecord[] = [];
for (let day = 0; day < 45; day++) {
	const count = [4, 6, 5, 7, 3, 1, 2][day % 7];
	for (let k = 0; k < count; k++) records.push(record(records.length, day));
}
const totalCost = sum(records);
export const cost: CostData = {
	totalCost,
	totalTokens: tokens(records),
	unpricedTokens: 0,
	dailyCosts: groupBy(records, (r) => r.date)
		.sort(([a], [b]) => (a < b ? -1 : 1))
		.map(([date, rs]) => ({ date, cost: sum(rs), sessions: rs })),
	projectCosts: groupBy(records, (r) => r.project)
		.map(([project, rs]) => ({ project, projectName: rs[0].projectName, totalCost: sum(rs), sessions: rs }))
		.sort((a, b) => b.totalCost - a.totalCost),
	modelCosts: models.map(({ model, displayName, provider }) => {
		const rs = records.filter((r) => r.model === model);
		return { model, displayName, provider, cost: sum(rs), percentage: Math.round((sum(rs) / totalCost) * 1000) / 10, totalTokens: tokens(rs), costAvailable: true };
	})
};

// ── Memory and usage ───────────────────────────────────────────────────

const memoryOf = (projectName: string, files: ProjectMemory['files']): ProjectMemory => ({
	provider: 'claudeCode',
	projectName,
	projectPath: `${HOME}/${projectName}`,
	memoryDirPath: `/Users/demo/.claude/projects/-Users-demo-code-${projectName}/memory`,
	files
});
export const memory: ProjectMemory[] = [
	memoryOf('web-app', [
		{
			filename: 'MEMORY.md',
			content:
				'# web-app\n\n## How we work\n\n- Use `pnpm`, not `npm`.\n- Tests live next to the code as `*.test.ts`.\n- One pull request per change. Screenshots for anything visible.\n\n## Auth\n\n- Providers are in `src/auth/providers.ts`; secrets come from `.env.local`.\n- The email login must keep working. See [auth notes](auth.md).\n\n## Things that went wrong before\n\n- `/login/:provider` also matches `/login/email`. Register the email route first.\n- The table re-renders when `style` is a new object. Keep it stable.\n'
		},
		{ filename: 'auth.md', content: '# Auth notes\n\nA first sign-in links to an existing account when the email is verified.\n' }
	]),
	memoryOf('api-server', [{ filename: 'MEMORY.md', content: '# api-server\n\n- The rate limiter uses Redis in production.\n' }]),
	memoryOf('cli-tools', [{ filename: 'MEMORY.md', content: '# cli-tools\n\n- Every command returns a `Result`.\n' }])
];

const nowSec = Math.floor(NOW / 1000);
export const usage: SubscriptionUsage[] = [
	{ provider: 'claudeCode', name: 'Claude Code', plan: 'Max', updatedAt: nowSec, message: null, windows: [
		{ label: '5-hour', usedPercent: 41, resetsAt: nowSec + 2 * 3600, windowSeconds: 18_000 },
		{ label: 'Weekly', usedPercent: 58, resetsAt: nowSec + 3 * 86_400, windowSeconds: 604_800 }
	] },
	{ provider: 'codex', name: 'Codex', plan: 'Pro', updatedAt: nowSec, message: null, windows: [
		{ label: '5-hour', usedPercent: 12, resetsAt: nowSec + 4 * 3600, windowSeconds: 18_000 },
		{ label: 'Weekly', usedPercent: 30, resetsAt: nowSec + 5 * 86_400, windowSeconds: 604_800 }
	] }
];

/** The same data with fewer tokens, so the rice stack stays among buildings. */
export const costFewTokens: CostData = {
	...cost,
	totalTokens: 233_200,
	dailyCosts: cost.dailyCosts.map((day) => ({
		...day,
		sessions: day.sessions.map((r) => ({ ...r, totalTokens: Math.round((r.totalTokens * 233_200) / cost.totalTokens) }))
	}))
};
