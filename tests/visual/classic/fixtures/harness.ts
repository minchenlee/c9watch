/**
 * `get_harness_doctor` fixtures (roadmap M2). The default one has nothing to
 * report, so the Monitor screenshots show no harness hint.
 */
import type { HarnessDoctorReport, HarnessHealth } from '../../../../src/lib/types';

const health = (h: Partial<HarnessHealth> & Pick<HarnessHealth, 'provider' | 'label' | 'state'>): HarnessHealth => ({
	support: 'supported',
	monitorHint: true,
	installedVersion: null,
	installedVersionSource: null,
	verifiedVersion: '',
	verifiedLine: 'minor',
	dataRoot: '~',
	dataRootState: 'missing',
	filesScanned: 0,
	recordsScanned: 0,
	unknownRecordTypes: {},
	unreadableRecords: 0,
	uncertainSessions: 0,
	reasons: [],
	...h
});

const claude = health({
	provider: 'claudeCode', label: 'Claude Code', state: 'verified', installedVersion: '2.1.329',
	installedVersionSource: 'binary', verifiedVersion: '2.1.329', dataRoot: '~/.claude/projects',
	dataRootState: 'readable', filesScanned: 6, recordsScanned: 1840
});
const pi = health({ provider: 'pi', label: 'Pi', state: 'notInstalled', verifiedVersion: '1.3.0', dataRoot: '~/.pi/agent/sessions' });
const opencode = health({
	provider: 'opencode', label: 'OpenCode', support: 'preview', monitorHint: false, state: 'notInstalled',
	verifiedVersion: '', dataRoot: '~/.local/share/opencode/opencode.db'
});

export const harnessDoctor: HarnessDoctorReport = {
	schema: 1,
	providers: [
		claude,
		health({
			provider: 'codex', label: 'Codex', state: 'verified', installedVersion: '0.171.0',
			installedVersionSource: 'binary', verifiedVersion: '0.171.0', dataRoot: '~/.codex/sessions',
			dataRootState: 'readable', filesScanned: 1, recordsScanned: 114
		}),
		health({ provider: 'cursor', label: 'Cursor', monitorHint: false, state: 'notInstalled', verifiedLine: 'exact', dataRoot: '~/.cursor/projects' }),
		pi,
		opencode
	]
};

/** A newer Codex and Cursor data: both unverified. Cursor is left out of
 * the Monitor hint (registry `monitorHint`), so only Codex is named. */
export const harnessDoctorAttention: HarnessDoctorReport = {
	schema: 1,
	providers: [
		claude,
		health({
			provider: 'codex', label: 'Codex', state: 'unverified', installedVersion: '0.172.0',
			installedVersionSource: 'binary', verifiedVersion: '0.171.0', dataRoot: '~/.codex/sessions',
			dataRootState: 'readable', filesScanned: 1, recordsScanned: 114,
			reasons: [{ code: 'notVerified', message: 'Codex 0.172.0 is installed; c9watch is verified with 0.171.x.' }]
		}),
		health({
			provider: 'cursor', label: 'Cursor', monitorHint: false, state: 'unverified', verifiedLine: 'exact', dataRoot: '~/.cursor/projects',
			dataRootState: 'readable', filesScanned: 1, recordsScanned: 14,
			reasons: [{ code: 'notVerified', message: 'No version of Cursor is verified yet.' }]
		}),
		pi,
		opencode
	]
};

/** Why the `harness: 'attention'` session's status is uncertain. */
export const uncertainReason = 'the stop reason "new_stop_reason"';
