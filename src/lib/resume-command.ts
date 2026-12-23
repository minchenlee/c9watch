import { PROVIDERS } from './provider';
import type { SessionProvider } from './types';

/** `text` inside double quotes for a POSIX shell. */
function quoted(text: string): string {
	return `"${text.replace(/["\\$`]/g, '\\$&')}"`;
}

/**
 * The command that continues a session in a terminal, from the harness
 * registry, or null for a harness whose resume command c9watch does not know.
 */
export function resumeCommand(provider: SessionProvider | undefined, sessionId: string, projectPath: string): string | null {
	const template = PROVIDERS.find((p) => p.id === (provider ?? 'claudeCode'))?.resumeCommand;
	if (!template) return null;
	const resume = template.replace('{id}', () => sessionId);
	return projectPath ? `cd ${quoted(projectPath)} && ${resume}` : resume;
}
