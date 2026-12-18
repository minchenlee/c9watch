import assert from 'node:assert/strict';
import { test } from 'node:test';
import { moduleUrl } from './typescript-fixture.mjs';

const group = await import(moduleUrl('../src/lib/project-group.ts'));

test('a session in a worktree groups under its repository', () => {
  assert.equal(group.projectKey({ repoRoot: '/r/web-app', projectPath: '/w/lisbon' }), '/r/web-app');
  assert.equal(group.projectKey({ repoRoot: null, projectPath: '/tmp/scratch' }), '/tmp/scratch');
  assert.equal(group.projectKey({ project: '/p/api' }), '/p/api');
});

test('project label is the folder name without .git', () => {
  assert.equal(group.projectLabel('/Users/me/projects/web-app'), 'web-app');
  assert.equal(group.projectLabel('/srv/git/tool.git'), 'tool');
  assert.equal(group.projectLabel('C:\\code\\api\\'), 'api');
});

test('worktree label hides names the branch already says', () => {
  assert.equal(group.worktreeLabel(null, 'main'), null);
  assert.equal(group.worktreeLabel('lisbon', 'minchen/settings-page'), 'lisbon');
  assert.equal(group.worktreeLabel('settings', 'feat/settings'), null);
  assert.equal(group.worktreeLabel('oauth-tests', 'worktree-oauth-tests'), null);
  assert.equal(group.worktreeLabel('lisbon', null), 'lisbon');
});
