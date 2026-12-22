/**
 * What a session is stopped on, in full: the command, file or question the
 * terminal shows. The card has one line of it, the overlay the whole thing.
 *
 * The backend sends the tool's input as `pendingToolInput` (conversation
 * class; its fields are not classified for remote clients, which show only
 * the tool's name). Every
 * function accepts unknown or malformed input and never throws.
 */

import type { Message, Session, ToolKind } from './types';
import { isQuestionTool } from './status-utils';
import { describeToolCall, parseToolUse } from './tool-calls';

export interface PendingOption {
	label: string;
	description: string;
}

export interface PendingQuestion {
	header: string;
	text: string;
	options: PendingOption[];
	/** More than one option may be picked. */
	multiple: boolean;
}

export type PendingRequest =
	| { kind: 'question'; questions: PendingQuestion[]; line: string }
	| { kind: 'approval'; tool: string; line: string; message: Message };

type PendingFields = Pick<Session, 'status' | 'pendingToolName' | 'modified'> &
	Partial<Pick<Session, 'pendingToolInput' | 'projectPath'>>;

const KINDS: Record<string, ToolKind> = {
	Bash: 'command',
	Edit: 'edit',
	MultiEdit: 'edit',
	NotebookEdit: 'edit',
	Write: 'write',
	WebFetch: 'fetch',
	WebSearch: 'webSearch',
	Agent: 'agent',
	Task: 'agent'
};

function record(value: unknown): Record<string, unknown> {
	return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

const str = (value: unknown): string => (typeof value === 'string' ? value : '');
const oneLine = (text: string): string => text.replace(/\s+/g, ' ').trim();

function readQuestions(input: unknown): PendingQuestion[] {
	const r = record(input);
	const list = Array.isArray(r.questions) ? r.questions : [r];
	return list
		.map((item) => {
			const q = record(item);
			return {
				header: str(q.header),
				text: str(q.question),
				multiple: q.multiSelect === true,
				options: (Array.isArray(q.options) ? q.options : [])
					.map((option) =>
						typeof option === 'string'
							? { label: option, description: '' }
							: { label: str(record(option).label), description: str(record(option).description) }
					)
					.filter((option) => option.label)
			};
		})
		.filter((question) => question.text);
}

/** The approval as a tool use row, so it is drawn like any other call. */
function toolMessage(tool: string, input: Record<string, unknown>, timestamp: string): Message {
	const mcp = /^mcp__(.+?)__(.+)$/s.exec(tool);
	const kind: ToolKind = mcp ? 'mcp' : (KINDS[tool] ?? 'other');
	return {
		timestamp,
		messageType: 'ToolUse',
		content: '',
		toolCall: {
			name: tool,
			input,
			kind,
			pairKey: 'pending',
			answered: false,
			...(mcp ? { mcp: { server: mcp[1], tool: mcp[2] } } : {}),
			...(kind === 'command' ? { command: str(input.command) } : {})
		}
	};
}

/** What the session waits on, or null when it waits on nothing c9watch can quote. */
export function pendingRequest(session: PendingFields): PendingRequest | null {
	if (session.status !== 'NeedsAttention' || !session.pendingToolName) return null;
	const input = record(session.pendingToolInput);
	if (Object.keys(input).length === 0) return null;
	const tool = session.pendingToolName;

	if (isQuestionTool(tool)) {
		const questions = readQuestions(input);
		if (questions.length === 0) return null;
		return { kind: 'question', questions, line: questions.map((q) => oneLine(q.text)).join(' · ') };
	}

	const message = toolMessage(tool, input, session.modified);
	const use = parseToolUse(message);
	let line: string;
	if (use.kind === 'command') {
		// The whole command, `cd …` included: it is what gets approved.
		line = oneLine(use.command);
	} else if (tool === 'ExitPlanMode') {
		line = 'Plan ready to review';
	} else {
		const view = describeToolCall(use, null, null, session.projectPath);
		line = oneLine([view.arg, use.kind === 'mcp' ? view.note : ''].filter(Boolean).join(' · '));
	}
	return { kind: 'approval', tool, line, message };
}
