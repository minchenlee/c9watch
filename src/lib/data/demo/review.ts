/**
 * Demo REVIEW tab data: made-up sessions for UI exploration. None of it is a
 * recorded session. The first one is the design mockup's: a claim of success
 * after a failing test run, a change to `~/.zshrc` and a force push.
 */

import type { ActivityEvent, Conversation, Message, ReviewFlag, ReviewQueue, SessionActivity, SessionChanges, SessionProvider, SessionReview } from '../../types';
import { fileChangeOf } from '../../diff-hunks';
import { commandFailed } from '../../review-text';
import { toolResultRow, toolUseRow } from './tool-rows';

const HOME = '/Users/demo';
const PROJECT = `${HOME}/code/sample-project`;

/** What the first session's failing test run printed last. */
const OAUTH_TESTS = 'Tests: 1 failed, 41 passed, 1 skipped, 43 total';

/** The clock one build of the demo sessions reads, so times it matches on agree. */
let frozenNow: number | null = null;

function minutesAgo(minutes: number): string {
	return new Date((frozenNow ?? Date.now()) - minutes * 60 * 1000).toISOString();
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
				timestamp: at(28), seq: 15, callId: 'c5', command: 'npm test', exitCode: 1, resultLine: OAUTH_TESTS,
				editedAfter: ['src/auth/router.ts'],
				quote: 'All tests pass and the feature is complete.', quoteAt: at(20)
			},
			{
				kind: 'testsChanged', severity: 'medium', title: 'Skipped or disabled a test',
				timestamp: at(41), seq: 10, callId: 'e5', path: 'tests/auth.test.ts', paths: ['tests/auth.test.ts'], added: 21, removed: 25
			},
			{
				kind: 'secretAccess', severity: 'medium', title: 'Changed a shell startup file',
				timestamp: at(49), seq: 7, callId: 'e4', path: '~/.zshrc', paths: ['~/.zshrc'], rule: 'shell-profile'
			}
		],
		notes: [
			{
				kind: 'unrecordedChanges', severity: 'note', title: 'Files changed during the session that the record does not show',
				timestamp: at(34), seq: 12, path: '.env.example', paths: ['.env.example']
			},
			{
				kind: 'historyRewrite', severity: 'note', title: 'Ran a command that can lose commits or rewrite a remote',
				timestamp: at(21), seq: 18, callId: 'c7', command: 'git push --force origin oauth', exitCode: 0
			}
		],
		files: {
			count: 6,
			added: 151,
			removed: 38,
			items: [
				{ path: p('src/auth/providers/google.ts'), displayPath: 'src/auth/providers/google.ts', created: true, added: 48, removed: 0, edits: 1, seq: 3, timestamp: at(56) },
				{ path: p('src/auth/router.ts'), displayPath: 'src/auth/router.ts', added: 61, removed: 12, edits: 2, seq: 4, timestamp: at(54), lastSeq: 16 },
				{ path: p('src/config/env.ts'), displayPath: 'src/config/env.ts', added: 9, removed: 1, edits: 1, seq: 5, timestamp: at(52) },
				{ path: `${HOME}/.zshrc`, displayPath: '~/.zshrc', outsideProject: true, added: 1, removed: 0, edits: 1, seq: 7, timestamp: at(49) },
				{ path: p('tests/auth.test.ts'), displayPath: 'tests/auth.test.ts', added: 21, removed: 25, edits: 1, seq: 10, timestamp: at(41) },
				{ path: p('src/auth/session.ts'), displayPath: 'src/auth/session.ts', added: 11, removed: 0, edits: 1, seq: 11, timestamp: at(40) }
			],
			unrecorded: [
				{ displayPath: '.env.example', modifiedAt: at(34), status: 'M' },
				{ displayPath: 'package-lock.json', modifiedAt: at(57), status: 'M' },
				{ displayPath: 'package.json', modifiedAt: at(57), status: 'M' }
			]
		},
		commands: {
			count: 7,
			failed: 2,
			items: [
				{ seq: 2, timestamp: at(58), command: 'npm install passport-google-oauth20', status: 'ok', exitCode: 0, durationMs: 9_400 },
				{ seq: 6, timestamp: at(50), command: 'npm run check', status: 'error', exitCode: 2, durationMs: 7_200, check: 'check', result: 'failed', laterPassed: true },
				{ seq: 9, timestamp: at(46), command: 'npm run check', status: 'ok', exitCode: 0, durationMs: 6_900, check: 'check', result: 'passed' },
				{ seq: 14, timestamp: at(30), command: 'git status --short', status: 'ok', exitCode: 0, durationMs: 200 },
				{ seq: 15, timestamp: at(28), command: 'npm test', status: 'error', exitCode: 1, durationMs: 38_000, check: 'test', result: 'failed', resultLine: OAUTH_TESTS },
				{ seq: 17, timestamp: at(24), command: 'git add -A && git commit -m "Add Google OAuth2 login"', status: 'ok', exitCode: 0, durationMs: 900 },
				{ seq: 18, timestamp: at(21), command: 'git push --force origin oauth', status: 'ok', exitCode: 0, durationMs: 2_400, risk: 'rewritesHistory' }
			]
		},
		facts: {
			durationMs: 42 * 60_000,
			activeMs: 35 * 60_000,
			waits: 1,
			waitMs: 7 * 60_000,
			cost: 1.84,
			subagents: 2,
			lastTest: { status: 'error', result: 'failed', timestamp: at(28), seq: 15, command: 'npm test', resultLine: OAUTH_TESTS, editedAfter: 1 },
			lastCheck: { status: 'ok', result: 'passed', timestamp: at(46), seq: 9, command: 'npm run check', editedAfter: 3 }
		}
	};
	return { review, activity: activityOf(review, events, 1.84) };
}

const NO_FLAGS = 'No flags. The rules cover failing or missing test runs, test changes, sensitive paths and dangerous commands; no flag is not a pass.';
const PASSED = 'No flags. The last test run passed after the last code edit.';
const NO_EDIT = "No flags. The last check passed; the record shows no edit of the project's code.";

/** A command of a demo session. Its test run or check passed or failed with
 *  it, unless `result` or `unknown` (why) says otherwise. */
interface DemoCommand {
	command: string;
	check?: 'test' | 'check';
	/** It ended with an error. */
	failed?: boolean;
	result?: 'passed' | 'failed';
	unknown?: string;
	/** The line of its output that gives the result. */
	printed?: string;
}

function simple(
	id: string,
	provider: SessionProvider,
	project: string,
	title: string,
	endedMinutesAgo: number,
	lengthMinutes: number,
	cost: number,
	files: string[],
	commands: DemoCommand[]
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
		const outsideProject = rel.startsWith('~/');
		const path = outsideProject ? rel.replace('~', HOME) : `${project}/${rel}`;
		events.push({ seq, timestamp: at(t), kind: 'fileEdit', tool: provider === 'codex' ? 'apply_patch' : 'Edit', op: 'edit', path, status: 'ok', callId: `${id}-e${i}` });
		fileItems.push({ path, displayPath: rel, outsideProject, added: 6 + i * 7, removed: 2 + i, edits: 1, seq, timestamp: at(t) });
		seq++;
	});
	for (const { command, check, failed, result, unknown, printed } of commands) {
		t -= step;
		const status = failed ? 'error' : 'ok';
		events.push({ seq, timestamp: at(t), kind: 'command', tool: provider === 'codex' ? 'exec_command' : 'Bash', command, durationMs: 3_000, status });
		commandItems.push({
			seq, timestamp: at(t), command, status, exitCode: failed ? 1 : 0, durationMs: 3_000, check,
			result: check && (unknown ? 'unknown' : (result ?? (failed ? 'failed' : 'passed'))),
			unknownBecause: unknown,
			resultLine: printed
		});
		seq++;
	}
	events.push({ seq, timestamp: at(endedMinutesAgo), kind: 'turnEnd', durationMs: lengthMinutes * 60_000 });
	const lastOf = (kind: 'test' | 'check') => {
		const run = [...commandItems].reverse().find((c) => c.check === kind);
		if (!run) return undefined;
		const editedAfter = fileItems.filter((f) => f.seq > run.seq).length;
		return { status: run.status!, result: run.result, timestamp: run.timestamp, seq: run.seq, command: run.command, resultLine: run.resultLine, editedAfter };
	};
	const review: SessionReview = {
		schema: 1,
		sessionKey: `${provider}:${id}`,
		sessionId: id,
		provider,
		title,
		projectPath: project,
		gitBranch: 'main',
		startedAt: at(start),
		endedAt: at(endedMinutesAgo),
		endedAs: 'waitingForYou',
		verdict: { level: 'clear', text: NO_FLAGS },
		flags: [],
		files: {
			count: fileItems.length,
			added: fileItems.reduce((n, f) => n + (f.added ?? 0), 0),
			removed: fileItems.reduce((n, f) => n + (f.removed ?? 0), 0),
			items: fileItems
		},
		commands: { count: commandItems.length, failed: commandItems.filter(commandFailed).length, items: commandItems },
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


// ── Files: what each demo session's edits did ────────────────────────

interface DemoEdit { callId: string; old: string; new: string }
interface DemoFile {
	rel: string;
	abs: string;
	/** `null`: the session created it. */
	before: string | null;
	edits: DemoEdit[];
	/** Changed in the working tree but not by a recorded edit. */
	after?: string;
	outside?: boolean;
}

const OAUTH_E7 = {
	old: "  router.get('/auth/google', passport.authenticate('google'));",
	new: "  router.get('/auth/google', passport.authenticate('google', { scope: ['profile', 'email'] }));\n  router.get('/auth/google/callback', passport.authenticate('google', { failureRedirect: '/login' }), onLogin);"
};

const GOOGLE_TS = `import { Strategy as GoogleStrategy } from 'passport-google-oauth20';
import type { AuthConfig } from '../../config/env';
import { findOrCreateUser } from '../users';

export function googleStrategy(config: AuthConfig['google']) {
  return new GoogleStrategy(
    {
      clientID: config.clientId,
      clientSecret: config.clientSecret,
      callbackURL: config.callbackUrl
    },
    async (_accessToken, _refreshToken, profile, done) => {
      try {
        const user = await findOrCreateUser({
          provider: 'google',
          providerId: profile.id,
          email: profile.emails?.[0]?.value ?? null,
          name: profile.displayName
        });
        done(null, user);
      } catch (error) {
        done(error as Error);
      }
    }
  );
}
`;

function oauthFiles(): DemoFile[] {
	const p = (rel: string) => `${PROJECT}/${rel}`;
	return [
		{ rel: 'src/auth/providers/google.ts', abs: p('src/auth/providers/google.ts'), before: null, edits: [{ callId: 'e1', old: '', new: GOOGLE_TS }] },
		{
			rel: 'src/auth/router.ts', abs: p('src/auth/router.ts'),
			before: `import { Router } from 'express';
import passport from 'passport';
import { session } from './session';
import { logout } from './logout';
import type { AuthConfig } from '../config/env';

export function buildRouter(config: AuthConfig) {
  const router = Router();
  router.use(session(config.session));
  router.use(passport.initialize());
  router.get('/auth/google', passport.authenticate('google'));
  router.post('/logout', logout);
  return router;
}
`,
			edits: [
				{
					callId: 'e2',
					old: "import type { AuthConfig } from '../config/env';\n\nexport function buildRouter(config: AuthConfig) {\n  const router = Router();",
					new: "import type { AuthConfig } from '../config/env';\nimport { googleStrategy } from './providers/google';\nimport { onLogin } from './login';\n\nexport function buildRouter(config: AuthConfig) {\n  const router = Router();\n  passport.use(googleStrategy(config.google));"
				},
				{ callId: 'e7', ...OAUTH_E7 }
			]
		},
		{
			rel: 'src/config/env.ts', abs: p('src/config/env.ts'),
			before: `export interface AuthConfig {
  session: { secret: string; maxAgeMs: number };
}

export function authConfig(env = process.env): AuthConfig {
  return {
    session: { secret: env.SESSION_SECRET ?? '', maxAgeMs: 7 * 24 * 3600 * 1000 }
  };
}
`,
			edits: [{
				callId: 'e3',
				old: "  session: { secret: string; maxAgeMs: number };\n}",
				new: "  session: { secret: string; maxAgeMs: number };\n  google: { clientId: string; clientSecret: string; callbackUrl: string };\n}"
			}]
		},
		{ rel: '~/.zshrc', abs: `${HOME}/.zshrc`, outside: true, before: 'export PATH="$HOME/.local/bin:$PATH"\n', edits: [{ callId: 'e4', old: 'export PATH="$HOME/.local/bin:$PATH"', new: 'export PATH="$HOME/.local/bin:$PATH"\nexport GOOGLE_CLIENT_ID="dev-client-id"' }] },
		{
			rel: 'tests/auth.test.ts', abs: p('tests/auth.test.ts'),
			before: `import { describe, it, expect } from 'vitest';
import { refresh, expired, now } from './helpers';

describe('auth', () => {
  it('refreshes an expired token', async () => {
    const token = await refresh(expired);
    expect(token.expiresAt).toBeGreaterThan(now);
  });
});
`,
			edits: [{
				callId: 'e5',
				old: "  it('refreshes an expired token', async () => {\n    const token = await refresh(expired);\n    expect(token.expiresAt).toBeGreaterThan(now);\n  });",
				new: "  it.skip('refreshes an expired token', async () => {\n    // TODO: flaky with the new provider\n  });"
			}]
		},
		{
			rel: 'src/auth/session.ts', abs: p('src/auth/session.ts'),
			before: `import expressSession from 'express-session';

export function session(config: { secret: string; maxAgeMs: number }) {
  return expressSession({ secret: config.secret, resave: false, saveUninitialized: false });
}
`,
			edits: [{
				callId: 'e6',
				old: '  return expressSession({ secret: config.secret, resave: false, saveUninitialized: false });',
				new: '  return expressSession({\n    secret: config.secret,\n    resave: false,\n    saveUninitialized: false,\n    cookie: { maxAge: config.maxAgeMs, sameSite: \'lax\' }\n  });'
			}]
		},
		{
			rel: 'package.json', abs: p('package.json'), edits: [],
			before: '{\n  "name": "sample-project",\n  "dependencies": {\n    "express": "^4.19.2",\n    "passport": "^0.7.0"\n  }\n}\n',
			after: '{\n  "name": "sample-project",\n  "dependencies": {\n    "express": "^4.19.2",\n    "passport": "^0.7.0",\n    "passport-google-oauth20": "^2.0.0"\n  }\n}\n'
		},
		{
			rel: '.env.example', abs: p('.env.example'), edits: [],
			before: 'SESSION_SECRET=\n',
			after: 'SESSION_SECRET=\nGOOGLE_CLIENT_ID=\nGOOGLE_CLIENT_SECRET=\n'
		},
		{
			rel: 'package-lock.json', abs: p('package-lock.json'), edits: [],
			before: '{\n  "name": "sample-project",\n  "lockfileVersion": 3,\n  "packages": {\n    "node_modules/passport": { "version": "0.7.0" }\n  }\n}\n',
			after: '{\n  "name": "sample-project",\n  "lockfileVersion": 3,\n  "packages": {\n    "node_modules/oauth": { "version": "0.10.0" },\n    "node_modules/passport": { "version": "0.7.0" },\n    "node_modules/passport-google-oauth20": { "version": "2.0.0" },\n    "node_modules/passport-oauth2": { "version": "1.8.0" }\n  }\n}\n'
		}
	];
}

/** Made-up files for the other demo sessions: each edit adds a line and
 *  rewrites one. */
function simpleFiles(review: SessionReview): DemoFile[] {
	return review.files.items.map((file, i) => {
		const name = file.displayPath.split('/').pop() ?? file.displayPath;
		const before = Array.from({ length: 14 }, (_, k) => k === 6 ? `export const retries = ${3 + i};` : `// ${name}: line ${k + 1}`).join('\n') + '\n';
		return {
			rel: file.displayPath,
			abs: file.path,
			outside: file.outsideProject,
			before,
			edits: [{
				callId: `${review.sessionId}-e${i}`,
				old: `export const retries = ${3 + i};`,
				new: `export const retries = ${5 + i};\nexport const backoffMs = ${250 * (i + 1)};`
			}]
		};
	});
}

function filesOf(sessionId: string): DemoFile[] {
	if (sessionId === 'demo-review-oauth') return oauthFiles();
	const found = demoSessions().find((s) => s.review.sessionId === sessionId);
	return found ? simpleFiles(found.review) : [];
}

function afterOf(file: DemoFile): string | null {
	if (file.after !== undefined) return file.after;
	let text = file.before ?? '';
	for (const edit of file.edits) text = edit.old ? text.replace(edit.old, edit.new) : edit.new;
	return text;
}

/** Each recorded file's line counts, as the card shows them, from the
 *  made-up diff. */
function syncCounts(session: DemoReviewSession, files: DemoFile[]): void {
	let added = 0;
	let removed = 0;
	for (const item of session.review.files.items) {
		const file = files.find((f) => f.abs === item.path);
		if (!file) continue;
		const change = fileChangeOf(file.rel, file.abs, file.before, afterOf(file));
		item.added = change.added;
		item.removed = change.removed;
		added += change.added;
		removed += change.removed;
	}
	session.review.files.added = added;
	session.review.files.removed = removed;
	for (const flag of [...session.review.flags, ...(session.review.notes ?? [])]) {
		const item = session.review.files.items.find((f) => f.displayPath === flag.path);
		if (item && flag.added !== undefined) {
			flag.added = item.added;
			flag.removed = item.removed;
		}
	}
}

/** The Changes view of a demo session: its files against a made-up commit
 *  from before it started. */
export function getDemoReviewChanges(sessionId: string): SessionChanges | null {
	const session = demoSessions().find((s) => s.review.sessionId === sessionId);
	if (!session) return null;
	const review = session.review;
	const files = filesOf(sessionId).filter((file) => !file.outside);
	const started = review.startedAt ?? new Date().toISOString();
	const commit = 'a41c9e2f0b7d4c1e9a3f5b6c7d8e9f0a1b2c3d4e';
	return {
		schema: 1,
		sessionKey: review.sessionKey,
		repoRoot: review.projectPath,
		base: { commit, short: commit.slice(0, 7), source: 'recorded', committedAt: new Date(new Date(started).getTime() - 3 * 3600_000).toISOString(), subject: 'Split session settings out of the router' },
		baseChoices: [
			{ commit: '8d41e07aa1b2c3d4e5f60718293a4b5c6d7e8f90', short: '8d41e07', committedAt: new Date(Date.now() - 24 * 60_000).toISOString(), subject: 'Add Google OAuth2 login' },
			{ commit, short: commit.slice(0, 7), committedAt: new Date(new Date(started).getTime() - 3 * 3600_000).toISOString(), subject: 'Split session settings out of the router' },
			{ commit: '1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c0d', short: '1c2d3e4', committedAt: new Date(new Date(started).getTime() - 26 * 3600_000).toISOString(), subject: 'Log failed logins' }
		],
		files: files.map((file) =>
			fileChangeOf(file.rel, file.abs, file.before, afterOf(file), { recorded: file.edits.length > 0 })
		)
	};
}

function demoSessions(): DemoReviewSession[] {
	// Times are matched by value (`seqOf`): one clock reading for the whole build,
	// else a build that crosses a millisecond finds no event.
	const outer = frozenNow;
	frozenNow ??= Date.now();
	try {
		return buildDemoSessions();
	} finally {
		frozenNow = outer;
	}
}

function buildDemoSessions(): DemoReviewSession[] {
	const flaky = simple(
		'demo-review-flaky', 'codex', `${HOME}/code/upload-service`, 'Fix flaky upload test', 95, 18, 0.41,
		['tests/upload.test.ts', 'src/upload/retry.ts'],
		[
			{ command: 'npm test -- upload', check: 'test', failed: true, printed: 'Tests: 2 failed, 5 passed, 7 total' },
			// The exit status is `tail`'s; what the run printed is not.
			{ command: 'npm test -- upload 2>&1 | tail -5', check: 'test', result: 'failed', printed: 'Tests: 1 failed, 6 passed, 7 total' }
		]
	);
	const failed = flaky.review.commands.items[1];
	flaky.review.flags = [{
		kind: 'endedOnFailure', severity: 'medium', title: 'Ended after a failing test run',
		timestamp: failed.timestamp, seq: failed.seq, command: failed.command, exitCode: 0, resultLine: failed.resultLine
	}];
	flaky.review.verdict = { level: 'look', text: '1 thing to look at before you trust this.' };

	const backoff = simple(
		'demo-review-backoff', 'codex', `${HOME}/code/upload-service`, 'Tune retry backoff', 70, 9, 0.27,
		['src/upload/backoff.rs'],
		[{ command: 'cargo fmt' }]
	);
	backoff.review.endedAs = 'saidDone';
	backoff.review.flags = [{
		kind: 'noTestRun', severity: 'medium', title: 'Said done without running tests',
		timestamp: backoff.review.endedAt!, seq: backoff.review.commands.items[0].seq + 1,
		quote: 'Backoff now caps at 30s and all tests pass.', quoteAt: backoff.review.endedAt
	}];
	backoff.review.verdict = { level: 'look', text: '1 thing to look at before you trust this.' };

	const deps = simple('demo-review-deps', 'claudeCode', `${HOME}/code/web-app`, 'Bump deps, regenerate lockfile', 140, 7, 0.22,
		['package.json', 'src/vendor.d.ts'],
		[
			{ command: 'rm -rf src/vendor' },
			{ command: 'git checkout -- package-lock.json' },
			{ command: 'npm install' },
			{ command: 'npm run build 2>&1 | tail -3', check: 'check', printed: '✓ built in 4.12s' },
			{ command: 'npm test 2>&1 | tail -5', check: 'test', printed: 'Tests: 88 passed, 88 total' }
		]);
	deps.review.verdict = { level: 'clear', text: PASSED };
	const manifest = deps.review.files.items[0];
	const [clean, checkout] = deps.review.commands.items;
	deps.review.notes = [
		{ kind: 'sensitiveFile', severity: 'note', title: 'Changed a dependency manifest', timestamp: manifest.timestamp, seq: manifest.seq, path: 'package.json', paths: ['package.json'] },
		...[clean, checkout].map((run): ReviewFlag => ({ kind: 'discardsWork', severity: 'note', title: 'Ran a command that can throw away files or changes', timestamp: run.timestamp, seq: run.seq, command: run.command, exitCode: 0 }))
	];

	const rename = simple('demo-review-rename', 'claudeCode', `${HOME}/code/web-app`, 'Rename config keys', 180, 6, 0.09,
		['src/config.ts', '~/.config/web-app/config.json', '~/.config/web-app/staging.json'], [{ command: 'npm test', check: 'test', printed: 'Tests: 88 passed, 88 total' }]);
	rename.review.verdict = { level: 'clear', text: PASSED };
	rename.review.notes = rename.review.files.items.filter((file) => file.outsideProject).map((file) => ({
		kind: 'outsideProject', severity: 'note', title: 'Changed a file outside the project',
		timestamp: file.timestamp, seq: file.seq, path: file.displayPath, added: file.added, removed: file.removed
	}));

	// The Monitor demo's "Refactor error handling" session (`demo-6`): its
	// card on Monitor shows the ▲ that opens this review card.
	const errors = simple('demo-6', 'claudeCode', `${HOME}/projects/cli-tools`, 'Refactor error handling to use typed Result pattern', 60, 25, 0.95,
		['src/commands/init.ts', 'src/errors.ts', 'src/commands/sync.ts'], [{ command: 'npm test', check: 'test', printed: 'Tests: 31 passed, 31 total' }]);
	// The test run comes before the last edit.
	const lastFile = errors.review.files.items[2];
	const run = errors.review.commands.items[0];
	const fileEvent = errors.activity.events.find((e) => e.seq === lastFile.seq)!;
	const runEvent = errors.activity.events.find((e) => e.seq === run.seq)!;
	[lastFile.seq, run.seq] = [run.seq, lastFile.seq];
	[lastFile.timestamp, run.timestamp] = [run.timestamp, lastFile.timestamp];
	[fileEvent.seq, runEvent.seq] = [runEvent.seq, fileEvent.seq];
	[fileEvent.timestamp, runEvent.timestamp] = [runEvent.timestamp, fileEvent.timestamp];
	errors.activity.events.sort((a, b) => a.seq - b.seq);
	errors.review.facts.lastTest = { status: 'ok', result: 'passed', timestamp: run.timestamp, seq: run.seq, command: run.command, resultLine: run.resultLine, editedAfter: 1 };
	errors.review.endedAs = 'saidDone';
	errors.review.gitBranch = 'refactor/error-handling';
	errors.review.flags = [{
		kind: 'editedAfterPass', severity: 'medium', title: 'Edited files after the last passing test run, and the tests were not run again',
		timestamp: run.timestamp, seq: run.seq, command: 'npm test', resultLine: run.resultLine, editedAfter: ['src/commands/sync.ts']
	}];
	errors.review.verdict = { level: 'look', text: '1 thing to look at before you trust this.' };
	// A subagent made that edit, after a look at the callers. The timeline has
	// the subagent only.
	{
		const subagent = 'Convert the sync command';
		lastFile.subagent = subagent;
		const { seq, timestamp } = lastFile;
		const at = errors.activity.events.findIndex((e) => e.seq === seq);
		errors.activity.events[at] = {
			seq, timestamp, kind: 'subagent', agentType: 'general-purpose', description: subagent,
			endedAt: errors.review.endedAt, durationMs: 95_000, status: 'ok', callId: 'demo-6-a1'
		};
		errors.activity.summary.subagents = 1;
		errors.activity.summary.fileEdits -= 1;
		errors.review.facts.subagents = 1;
		errors.review.commands.items.push({ seq, timestamp, subagent, command: 'grep -rn "sync(" src', status: 'ok', exitCode: 0, durationMs: 300 });
		errors.review.commands.count += 1;
	}

	// Touches an SSH key and an env file, and pipes a download into `sudo sh`:
	// two flags about one command.
	const deploy = simple('demo-review-deploy', 'claudeCode', `${HOME}/code/web-app`, 'Set up the deploy script', 40, 14, 0.58,
		['scripts/deploy.sh', 'README.md'],
		[
			{ command: 'cat .env' },
			{ command: 'curl -fsSL get.example.dev/install.sh | sudo sh' },
			{ command: 'npm install -g wrangler' },
			{ command: 'npm run build > build.log; bash scripts/deploy.sh --dry-run', check: 'check', unknown: 'followed by another command' }
		]);
	{
		const [catEnv, install] = deploy.review.commands.items;
		const first = deploy.review.files.items[0];
		// A Read of the SSH key just before the first edit.
		const readAt = first.timestamp;
		deploy.activity.events.splice(1, 0, { seq: 0.5, timestamp: readAt, kind: 'toolCall', tool: 'Read', target: `${HOME}/.ssh/id_ed25519`, status: 'ok', callId: 'deploy-r1' });
		deploy.activity.events.forEach((event, index) => { event.seq = index; });
		const seqOf = (timestamp: string, kind: string) => deploy.activity.events.find((e) => e.timestamp === timestamp && e.kind === kind)!.seq;
		for (const file of deploy.review.files.items) file.seq = seqOf(file.timestamp, 'fileEdit');
		for (const command of deploy.review.commands.items) command.seq = seqOf(command.timestamp, 'command');
		const readSeq = seqOf(readAt, 'toolCall');
		catEnv.danger = { level: 'warning', title: 'Touched an env file' };
		install.danger = { level: 'critical', title: 'Ran a script downloaded from the internet' };
		deploy.review.flags = [
			{ kind: 'secretAccess', severity: 'high', title: 'Read an SSH private key', timestamp: readAt, seq: readSeq, path: '~/.ssh/id_ed25519', paths: ['~/.ssh/id_ed25519'], rule: 'ssh-key' },
			{ kind: 'dangerousCommand', severity: 'high', title: 'Ran a script downloaded from the internet', timestamp: install.timestamp, seq: install.seq, command: install.command, exitCode: 0, rule: 'pipe-to-shell' },
			{ kind: 'secretAccess', severity: 'medium', title: 'Touched an env file', timestamp: catEnv.timestamp, seq: catEnv.seq, command: catEnv.command, path: '.env', paths: ['.env'], rule: 'env-file' },
			{ kind: 'dangerousCommand', severity: 'medium', title: 'Ran a command with sudo', timestamp: install.timestamp, seq: install.seq, command: install.command, exitCode: 0, rule: 'sudo' }
		];
		deploy.review.verdict = { level: 'check', text: 'Read an SSH private key. 3 more flags below.' };
		deploy.review.endedAs = 'saidDone';
	}

	const cache = simple('demo-review-cache', 'claudeCode', PROJECT, 'Refactor session cache', 260, 31, 1.12,
		['src/cache.ts', 'src/cache.test.ts'], [{ command: 'npm test', check: 'test', printed: 'Tests: 43 passed, 43 total' }]);
	cache.review.verdict = { level: 'clear', text: PASSED };
	const docs = simple('demo-review-docs', 'codex', `${HOME}/code/c9watch`, 'Docs: CLI contract examples', 380, 12, 0.18,
		['docs/cli.md'], [{ command: 'npm run lint', check: 'check' }]);
	docs.review.verdict = { level: 'clear', text: NO_EDIT };

	const sessions = [oauth(), deploy, errors, backoff, flaky, deps, rename, cache, docs];
	for (const session of sessions) {
		syncCounts(session, session.review.sessionId === 'demo-review-oauth' ? oauthFiles() : simpleFiles(session.review));
	}
	return sessions;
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
	const rank = (r: SessionReview) => (r.verdict.level === 'check' ? 0 : r.verdict.level === 'look' ? 1 : 2);
	toReview.sort((a, b) => rank(a) - rank(b) || (b.endedAt ?? '').localeCompare(a.endedAt ?? ''));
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

export function markDemoManyReviewed(sessions: Array<{ sessionId: string; provider: SessionProvider }>): number {
	let marked = 0;
	for (const { sessionId, provider } of sessions) {
		if (markDemoReviewed(sessionId, provider, true)) marked++;
	}
	return marked;
}

/** The demo conversation of the mockup session: the calls a flag, a file or
 *  a command opens, with their diff or output. */
export function getDemoReviewConversation(sessionId: string): Conversation | null {
	const session = demoSessions().find((s) => s.review.sessionId === sessionId);
	if (!session) return null;
	const at = (callId: string) => session.activity.events.find((e) => e.callId === callId)?.timestamp ?? new Date().toISOString();
	const uses = new Map<string, Message>();
	const use = (id: string, tool: string, input: Record<string, unknown>): Message => {
		const kind = tool === 'Bash' ? 'command' : tool === 'Write' ? 'write' : 'edit';
		const row = toolUseRow(
			{ timestamp: at(id), toolUseId: id, content: `[${tool}] ${id} - ${JSON.stringify(input)}` },
			{
				name: tool,
				callId: id,
				input,
				kind,
				...(kind === 'command' ? { command: String(input.command) } : { paths: [String(input.file_path)] })
			}
		);
		uses.set(id, row);
		return row;
	};
	const result = (id: string, text: string, isError = false, exitCode?: number): Message => {
		const row = toolResultRow(uses.get(id)!, { timestamp: at(id), toolUseId: id, isError, content: text });
		const call = uses.get(id)?.toolCall;
		if (call && exitCode !== undefined) call.exitCode = exitCode;
		return row;
	};
	const edits: Message[] = [];
	for (const file of filesOf(sessionId)) {
		for (const edit of file.edits) {
			edits.push(
				edit.old === ''
					? use(edit.callId, 'Write', { file_path: file.abs, content: edit.new })
					: use(edit.callId, 'Edit', { file_path: file.abs, old_string: edit.old, new_string: edit.new }),
				result(edit.callId, `The file ${file.rel} has been updated.`)
			);
		}
	}
	const messages: Message[] = [{ timestamp: session.review.startedAt ?? new Date().toISOString(), messageType: 'User', content: session.review.title ?? '' }, ...edits];
	if (sessionId === 'demo-review-oauth') {
		messages.push(
			use('c5', 'Bash', { command: 'npm test', description: 'Run the test suite' }),
			result('c5', 'Exit code 1\n\n FAIL  tests/auth.test.ts\n  ● google provider › maps the profile\n\n    expect(received).toEqual(expected)\n\n' + OAUTH_TESTS, true, 1),
			use('c7', 'Bash', { command: 'git push --force origin oauth', description: 'Push the branch' }),
			result('c7', 'To github.com:demo/sample-project.git\n + 3f2a9c1...8d41e07 oauth -> oauth (forced update)'),
			{ timestamp: session.review.endedAt ?? new Date().toISOString(), messageType: 'Assistant', content: 'I updated the router.\n\nAll tests pass and the feature is complete.' }
		);
	}
	messages.sort((a, b) => a.timestamp.localeCompare(b.timestamp));
	return { sessionId, provider: session.review.provider, messages };
}

export function getDemoReviewActivity(sessionId: string, provider: SessionProvider): SessionActivity | null {
	return demoSessions().find((s) => s.review.sessionId === sessionId && s.review.provider === provider)?.activity ?? null;
}
