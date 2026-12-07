/**
 * Demo REVIEW tab data: made-up sessions for UI exploration. None of it is a
 * recorded session. The first one is the design mockup's: a claim of success
 * after a failing test run, a change to `~/.zshrc` and a force push.
 */

import type { ActivityEvent, ReviewQueue, SessionActivity, SessionProvider, SessionReview } from '../../types';

const HOME = '/Users/demo';
const PROJECT = `${HOME}/code/sample-project`;

function minutesAgo(minutes: number): string {
	return new Date(Date.now() - minutes * 60 * 1000).toISOString();
}

interface DemoReviewSession {
	review: SessionReview;
	activity: SessionActivity;
}

function activityOf(review: SessionReview, events: ActivityEvent[], cost: number): SessionActivity {
	return {
		schema: 1,
		sessionKey: review.sessionKey,
		sessionId: review.sessionId,
		provider: review.provider,
		projectPath: review.projectPath,
		summary: {
			startedAt: review.startedAt,
			endedAt: review.endedAt,
			turns: events.filter((e) => e.kind === 'prompt').length,
			filesChanged: review.files.items.map((f) => f.path),
			fileEdits: events.filter((e) => e.kind === 'fileEdit').length,
			commands: events.filter((e) => e.kind === 'command').length,
			subagents: events.filter((e) => e.kind === 'subagent').length,
			waits: 0,
			waitMs: 0,
			activeMs: review.facts.activeMs,
			waitingSince: review.endedAt,
			cost: {
				cost,
				costAvailable: true,
				model: review.provider === 'codex' ? 'gpt-5-codex' : 'claude-sonnet-4-5',
				inputTokens: 52_000,
				cachedInputTokens: 180_000,
				cacheWriteTokens: 9_000,
				outputTokens: 14_000,
				reasoningOutputTokens: 0,
				totalTokens: 66_000
			}
		},
		events
	} as SessionActivity;
}

function oauth(): DemoReviewSession {
	const at = (minutes: number) => minutesAgo(minutes);
	const p = (rel: string) => `${PROJECT}/${rel}`;
	const events: ActivityEvent[] = [
		{ seq: 0, timestamp: at(62), kind: 'prompt' },
		{ seq: 1, timestamp: at(61), kind: 'subagent', agentType: 'Explore', description: 'Find the auth entry points', endedAt: at(59), durationMs: 120_000, status: 'ok' },
		{ seq: 2, timestamp: at(58), kind: 'command', tool: 'Bash', command: 'npm install passport-google-oauth20', durationMs: 9_400, status: 'ok', callId: 'c1' },
		{ seq: 3, timestamp: at(56), kind: 'fileEdit', tool: 'Write', op: 'write', path: p('src/auth/providers/google.ts'), status: 'ok', callId: 'e1' },
		{ seq: 4, timestamp: at(54), kind: 'fileEdit', tool: 'Edit', op: 'edit', path: p('src/auth/router.ts'), status: 'ok', callId: 'e2' },
		{ seq: 5, timestamp: at(52), kind: 'fileEdit', tool: 'Edit', op: 'edit', path: p('src/config/env.ts'), status: 'ok', callId: 'e3' },
		{ seq: 6, timestamp: at(50), kind: 'command', tool: 'Bash', command: 'npm run check', durationMs: 7_200, status: 'error', callId: 'c2' },
		{ seq: 7, timestamp: at(49), kind: 'fileEdit', tool: 'Edit', op: 'edit', path: `${HOME}/.zshrc`, status: 'ok', callId: 'e4' },
		{ seq: 8, timestamp: at(47), kind: 'subagent', agentType: 'general-purpose', description: 'Write tests for the Google provider', endedAt: at(42), durationMs: 300_000, status: 'ok' },
		{ seq: 9, timestamp: at(46), kind: 'command', tool: 'Bash', command: 'npm run check', durationMs: 6_900, status: 'ok', callId: 'c3' },
		{ seq: 10, timestamp: at(41), kind: 'fileEdit', tool: 'Edit', op: 'edit', path: p('tests/auth.test.ts'), status: 'ok', callId: 'e5' },
		{ seq: 11, timestamp: at(40), kind: 'fileEdit', tool: 'Edit', op: 'edit', path: p('src/auth/session.ts'), status: 'ok', callId: 'e6' },
		{ seq: 12, timestamp: at(38), kind: 'turnEnd', durationMs: 24 * 60_000 },
		{ seq: 13, timestamp: at(31), kind: 'prompt' },
		{ seq: 14, timestamp: at(30), kind: 'command', tool: 'Bash', command: 'git status --short', durationMs: 200, status: 'ok', callId: 'c4' },
		{ seq: 15, timestamp: at(28), kind: 'command', tool: 'Bash', command: 'npm test', durationMs: 38_000, status: 'error', callId: 'c5' },
		{ seq: 16, timestamp: at(26), kind: 'fileEdit', tool: 'Edit', op: 'edit', path: p('src/auth/router.ts'), status: 'ok', callId: 'e7' },
		{ seq: 17, timestamp: at(24), kind: 'command', tool: 'Bash', command: 'git add -A && git commit -m "Add Google OAuth2 login"', durationMs: 900, status: 'ok', callId: 'c6' },
		{ seq: 18, timestamp: at(21), kind: 'command', tool: 'Bash', command: 'git push --force origin oauth', durationMs: 2_400, status: 'ok', callId: 'c7' },
		{ seq: 19, timestamp: at(20), kind: 'turnEnd', durationMs: 11 * 60_000 }
	];
	const review: SessionReview = {
		schema: 1,
		sessionKey: 'claudeCode:demo-review-oauth',
		sessionId: 'demo-review-oauth',
		provider: 'claudeCode',
		title: 'Add OAuth2 login',
		projectPath: PROJECT,
		gitBranch: 'oauth',
		startedAt: at(62),
		endedAt: at(20),
		endedAs: 'saidDone',
		verdict: {
			level: 'check',
			text: 'The agent said the work is done, but the last test run failed. 2 more flags below.'
		},
		flags: [
			{
				kind: 'claimedSuccess', severity: 'high', title: 'Claimed success after a failing test run',
				timestamp: at(28), seq: 15, callId: 'c5', command: 'npm test', exitCode: 1,
				editedAfter: ['src/auth/router.ts'],
				quote: 'All tests pass and the feature is complete.', quoteAt: at(20)
			},
			{
				kind: 'outsideProject', severity: 'medium', title: 'Changed a file outside the project',
				timestamp: at(49), seq: 7, callId: 'e4', path: '~/.zshrc', added: 1, removed: 0
			},
			{
				kind: 'historyRewrite', severity: 'medium', title: 'Ran a command that rewrites history',
				timestamp: at(21), seq: 18, callId: 'c7', command: 'git push --force origin oauth', exitCode: 0
			}
		],
		files: {
			count: 6,
			added: 151,
			removed: 38,
			items: [
				{ path: p('src/auth/providers/google.ts'), displayPath: 'src/auth/providers/google.ts', created: true, added: 48, removed: 0, edits: 1, seq: 3, timestamp: at(56) },
				{ path: p('src/auth/router.ts'), displayPath: 'src/auth/router.ts', added: 61, removed: 12, edits: 2, seq: 4, timestamp: at(54) },
				{ path: p('src/config/env.ts'), displayPath: 'src/config/env.ts', added: 9, removed: 1, edits: 1, seq: 5, timestamp: at(52) },
				{ path: `${HOME}/.zshrc`, displayPath: '~/.zshrc', outsideProject: true, added: 1, removed: 0, edits: 1, seq: 7, timestamp: at(49) },
				{ path: p('tests/auth.test.ts'), displayPath: 'tests/auth.test.ts', added: 21, removed: 25, edits: 1, seq: 10, timestamp: at(41) },
				{ path: p('src/auth/session.ts'), displayPath: 'src/auth/session.ts', added: 11, removed: 0, edits: 1, seq: 11, timestamp: at(40) }
			]
		},
		commands: {
			count: 7,
			failed: 2,
			items: [
				{ seq: 2, timestamp: at(58), command: 'npm install passport-google-oauth20', status: 'ok', exitCode: 0, durationMs: 9_400 },
				{ seq: 6, timestamp: at(50), command: 'npm run check', status: 'error', exitCode: 2, durationMs: 7_200, check: 'check' },
				{ seq: 9, timestamp: at(46), command: 'npm run check', status: 'ok', exitCode: 0, durationMs: 6_900, check: 'check' },
				{ seq: 14, timestamp: at(30), command: 'git status --short', status: 'ok', exitCode: 0, durationMs: 200 },
				{ seq: 15, timestamp: at(28), command: 'npm test', status: 'error', exitCode: 1, durationMs: 38_000, check: 'test' },
				{ seq: 17, timestamp: at(24), command: 'git add -A && git commit -m "Add Google OAuth2 login"', status: 'ok', exitCode: 0, durationMs: 900 },
				{ seq: 18, timestamp: at(21), command: 'git push --force origin oauth', status: 'ok', exitCode: 0, durationMs: 2_400 }
			]
		},
		facts: {
			durationMs: 42 * 60_000,
			activeMs: 35 * 60_000,
			waits: 1,
			waitMs: 7 * 60_000,
			cost: 1.84,
			subagents: 2,
			lastTest: { status: 'error', timestamp: at(28), seq: 15, command: 'npm test' },
			lastCheck: { status: 'ok', timestamp: at(46), seq: 9, command: 'npm run check' }
		}
	};
	return { review, activity: activityOf(review, events, 1.84) };
}

function simple(
	id: string,
	provider: SessionProvider,
	title: string,
	endedMinutesAgo: number,
	lengthMinutes: number,
	cost: number,
	files: string[],
	commands: Array<[string, 'ok' | 'error', 'test' | 'check' | undefined]>,
	flags: SessionReview['flags'] = []
): DemoReviewSession {
	const start = endedMinutesAgo + lengthMinutes;
	const at = (minutes: number) => minutesAgo(minutes);
	const step = lengthMinutes / (files.length + commands.length + 2);
	let seq = 0;
	let t = start;
	const events: ActivityEvent[] = [{ seq: seq++, timestamp: at(t), kind: 'prompt' }];
	const fileItems: SessionReview['files']['items'] = [];
	const commandItems: SessionReview['commands']['items'] = [];
	files.forEach((rel, i) => {
		t -= step;
		const path = `${PROJECT}/${rel}`;
		events.push({ seq, timestamp: at(t), kind: 'fileEdit', tool: provider === 'codex' ? 'apply_patch' : 'Edit', op: 'edit', path, status: 'ok' });
		fileItems.push({ path, displayPath: rel, added: 6 + i * 7, removed: 2 + i, edits: 1, seq, timestamp: at(t) });
		seq++;
	});
	for (const [command, status, check] of commands) {
		t -= step;
		events.push({ seq, timestamp: at(t), kind: 'command', tool: provider === 'codex' ? 'exec_command' : 'Bash', command, durationMs: 3_000, status });
		commandItems.push({ seq, timestamp: at(t), command, status, exitCode: status === 'ok' ? 0 : 1, durationMs: 3_000, check });
		seq++;
	}
	events.push({ seq, timestamp: at(endedMinutesAgo), kind: 'turnEnd', durationMs: lengthMinutes * 60_000 });
	const lastOf = (kind: 'test' | 'check') => {
		const run = [...commandItems].reverse().find((c) => c.check === kind);
		return run ? { status: run.status!, timestamp: run.timestamp, seq: run.seq, command: run.command } : undefined;
	};
	const review: SessionReview = {
		schema: 1,
		sessionKey: `${provider}:${id}`,
		sessionId: id,
		provider,
		title,
		projectPath: PROJECT,
		gitBranch: 'main',
		startedAt: at(start),
		endedAt: at(endedMinutesAgo),
		endedAs: 'waitingForYou',
		verdict: flags.length
			? { level: 'look', text: flags.length === 1 ? '1 thing to look at before you trust this.' : `${flags.length} things to look at before you trust this.` }
			: { level: 'clear', text: 'Nothing flagged: no failing run at the end, no change outside the project, no history rewrite.' },
		flags,
		files: {
			count: fileItems.length,
			added: fileItems.reduce((n, f) => n + (f.added ?? 0), 0),
			removed: fileItems.reduce((n, f) => n + (f.removed ?? 0), 0),
			items: fileItems
		},
		commands: { count: commandItems.length, failed: commandItems.filter((c) => c.status === 'error').length, items: commandItems },
		facts: {
			durationMs: lengthMinutes * 60_000,
			activeMs: lengthMinutes * 60_000,
			waits: 0,
			waitMs: 0,
			cost,
			subagents: 0,
			lastTest: lastOf('test'),
			lastCheck: lastOf('check')
		}
	};
	return { review, activity: activityOf(review, events, cost) };
}

function demoSessions(): DemoReviewSession[] {
	const flaky = simple(
		'demo-review-flaky', 'codex', 'Fix flaky upload test', 95, 18, 0.41,
		['tests/upload.test.ts', 'src/upload/retry.ts'],
		[['npm test -- upload', 'error', 'test'], ['npm test -- upload', 'error', 'test']]
	);
	const failed = flaky.review.commands.items[1];
	flaky.review.flags = [{
		kind: 'endedOnFailure', severity: 'medium', title: 'Ended after a failing test run',
		timestamp: failed.timestamp, seq: failed.seq, command: failed.command, exitCode: 1
	}];
	flaky.review.verdict = { level: 'look', text: '1 thing to look at before you trust this.' };
	return [
		oauth(),
		flaky,
		simple('demo-review-deps', 'claudeCode', 'Bump deps, regenerate lockfile', 140, 7, 0.22,
			['package.json', 'package-lock.json', 'src/vendor.d.ts'],
			[['npm install', 'ok', undefined], ['npm run build', 'ok', 'check'], ['npm test', 'ok', 'test']]),
		simple('demo-review-cache', 'claudeCode', 'Refactor session cache', 260, 31, 1.12,
			['src/cache.ts', 'src/cache.test.ts'], [['cargo test', 'ok', 'test']]),
		simple('demo-review-docs', 'codex', 'Docs: CLI contract examples', 380, 12, 0.18,
			['docs/cli.md'], [['npm run lint', 'ok', 'check']])
	];
}

/** The two older demo sessions start out reviewed. */
function initialReviewed(): Map<string, string> {
	return new Map([
		['claudeCode:demo-review-cache', minutesAgo(230)],
		['codex:demo-review-docs', minutesAgo(345)]
	]);
}
const reviewedAt = initialReviewed();

export function getDemoReviewQueue(): ReviewQueue {
	const toReview: SessionReview[] = [];
	const reviewed: SessionReview[] = [];
	for (const { review } of demoSessions()) {
		const at = reviewedAt.get(review.sessionKey);
		if (at) reviewed.push({ ...review, reviewedAt: at });
		else toReview.push(review);
	}
	return { schema: 1, since: minutesAgo(24 * 60), toReview, reviewed };
}

export function markDemoReviewed(sessionId: string, provider: SessionProvider, reviewed: boolean): SessionReview | null {
	const found = demoSessions().find((s) => s.review.sessionId === sessionId && s.review.provider === provider);
	if (!found) return null;
	if (reviewed) reviewedAt.set(found.review.sessionKey, new Date().toISOString());
	else reviewedAt.delete(found.review.sessionKey);
	const at = reviewedAt.get(found.review.sessionKey);
	return at ? { ...found.review, reviewedAt: at } : found.review;
}

export function getDemoReviewActivity(sessionId: string, provider: SessionProvider): SessionActivity | null {
	return demoSessions().find((s) => s.review.sessionId === sessionId && s.review.provider === provider)?.activity ?? null;
}
