/**
 * The words of the review card (REVIEW tab): how a run ended, and the
 * card's notes put together. The rules are the core's (`session::review`);
 * nothing here decides a result.
 */
import type { TimelineEvent } from './timeline';
import type { ReviewCommand, ReviewFlag, ReviewLastRun, SessionReview } from './types';

/** `unknownBecause` of a run that ran no test: there is no result to know. */
const RAN_NO_TEST = new Set(['no test ran', 'did not start', 'did not run']);

function plural(n: number, word: string): string {
	return `${n} ${word}${n === 1 ? '' : 's'}`;
}

/** It ended with an error, or the tests it ran did not pass: `npm test |
 *  tail` ends with exit status 0 when they fail. */
export function commandFailed(command: ReviewCommand): boolean {
	return command.status === 'error' || command.result === 'failed';
}

/** How a command ended: `exit 1`, `failed, later passed`, `no test ran`.
 *  `why`: also why a result is not known. */
export function commandNote(command: ReviewCommand, why = false): string {
	const { result, unknownBecause: because } = command;
	if (result === 'unknown') {
		if (because && RAN_NO_TEST.has(because)) return because;
		return because && why ? `result unknown (${because})` : 'result unknown';
	}
	if (commandFailed(command)) {
		const how = command.exitCode ? `exit ${command.exitCode}` : 'failed';
		return command.laterPassed ? `${how}, later passed` : how;
	}
	if (command.risk === 'rewritesOwnHistory') return 'rewrites own commits';
	if (result === 'passed') return 'passed';
	return command.status === 'ok' ? 'ok' : 'no result';
}

/** Red for a command that failed or that a critical rule flags; amber for
 *  another flagged one, and for a run whose result is not known. */
export function commandTone(command: ReviewCommand): 'bad' | 'warn' | null {
	if (commandFailed(command) && !command.laterPassed) return 'bad';
	if (command.danger?.level === 'critical') return 'bad';
	const flagged = command.danger !== undefined || command.risk === 'forcesMain' || command.risk === 'skipsHooks';
	return flagged || command.result === 'unknown' ? 'warn' : null;
}

/** Whose work it is, when it is not the main agent's. */
export function bySubagent(item: { subagent?: string } | null | undefined): string {
	return item?.subagent ? `By a subagent: ${item.subagent}` : '';
}

/** The timeline of the card's session, with its runs as the card has them:
 *  an activity knows only that the command (`npm test | tail`) ended well.
 *  It has the subagents, but not what they ran. */
export function withResults(events: TimelineEvent[], commands: ReviewCommand[]): TimelineEvent[] {
	const own = commands.filter((command) => !command.subagent);
	const results = new Map(own.map((command) => [`activity-${command.seq}`, command.result]));
	return events.map((event) => {
		const result = results.get(event.id);
		if (event.status !== 'success' || result === undefined || result === 'passed') return event;
		return { ...event, status: result === 'failed' ? 'error' : 'neutral' };
	});
}

/** How the failed run of a flag ended. */
export function failedHow(flag: ReviewFlag): string {
	return flag.exitCode ? `exited ${flag.exitCode}` : 'failed';
}

/** What the record does not show after the failed run of a flag. */
export function missingAfter(flag: ReviewFlag): string {
	if (flag.title.endsWith('not run again')) return 'not run again';
	return `no passing ${flag.title.endsWith('test run') ? 'test run' : 'check'} after`;
}

/** The card's sentence in pieces, `code` where it quotes a command or a file.
 *  The label in front of it already says that there are no flags. */
export function verdictParts(text: string): { text: string; code: boolean }[] {
	return text
		.replace(/^No flags\. (?=.)/, '')
		.split('`')
		.map((part, index) => ({ text: part, code: index % 2 === 1 }))
		.filter((part) => part.text !== '');
}

/** What passed last on a `passed` card: its tests, or only a check. */
export function passedWhat(review: SessionReview): 'tests' | 'check' {
	return review.facts.lastTest ? 'tests' : 'check';
}

export interface LastRunText {
	/** `null`: no test run and no check. */
	run: ReviewLastRun | null;
	label: 'Last test run' | 'Last check';
	text: string;
	tone: 'none' | 'warn' | 'bad' | 'ok';
}

/** The card's box for the last test run, or check when there is none. */
export function lastRunText(review: SessionReview): LastRunText {
	const { lastTest, lastCheck } = review.facts;
	const run = lastTest ?? lastCheck ?? null;
	const label = run && !lastTest ? 'Last check' : 'Last test run';
	if (!run) return { run, label, text: 'none', tone: 'none' };
	const result = run.result ?? (run.status === 'error' ? 'failed' : 'passed');
	if (result === 'unknown') return { run, label, text: 'result unknown', tone: 'warn' };
	if (result === 'failed') return { run, label, text: 'failed', tone: 'bad' };
	const after = run.editedAfter ?? 0;
	return after > 0
		? { run, label, text: `passed, ${plural(after, 'file')} edited after`, tone: 'warn' }
		: { run, label, text: 'passed', tone: 'ok' };
}

export interface NoteGroup {
	/** The title of one of them. */
	key: string;
	/** `Changed 4 files outside the project`. */
	title: string;
	notes: ReviewFlag[];
	/** The files or commands the notes are about. */
	about: string[];
}

/** What a note or a flag is about: its files, else its command. */
export function aboutOf(note: ReviewFlag): string[] {
	if (note.paths && note.paths.length > 0) return note.paths;
	return [note.path ?? note.command].filter((name): name is string => name !== undefined);
}

/** `Changed a file outside the project`, for several of them. */
function titleFor(title: string, count: number): string {
	if (count < 2) return title;
	const counted = title.replace(/ a (file|command) /, (_, word: string) => ` ${count} ${word}s `);
	return counted === title ? `${title} (${count})` : counted;
}

/** The card's notes, those with one title together, in the card's order. */
export function noteGroups(notes: ReviewFlag[] | undefined): NoteGroup[] {
	const groups = new Map<string, ReviewFlag[]>();
	for (const note of notes ?? []) groups.set(note.title, [...(groups.get(note.title) ?? []), note]);
	return [...groups].map(([key, same]) => ({
		key,
		title: titleFor(key, same.length),
		notes: same,
		about: [...new Set(same.flatMap(aboutOf))]
	}));
}
