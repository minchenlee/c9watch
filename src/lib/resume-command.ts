import type { SessionProvider } from './types';

/** `text` inside double quotes for a POSIX shell. */
function quoted(text: string): string {
	return `"${text.replace(/["\\$`]/g, '\\$&')}"`;
}

/**
 * The command that continues a session in a terminal, or null for a harness
 * whose resume command c9watch does not know. Never guess one: a wrong
 * command starts a new session of another tool.
 */
export function resumeCommand(provider: SessionProvider | undefined, sessionId: string, projectPath: string): string | null {
	const resume =
		(provider ?? 'claudeCode') === 'claudeCode' ? `claude --resume ${sessionId}`
		: provider === 'codex' ? `codex resume ${sessionId}`
		: null;
	if (!resume) return null;
	return projectPath ? `cd ${quoted(projectPath)} && ${resume}` : resume;
}
