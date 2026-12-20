/**
 * Input an agent's transcript records as a user turn although another
 * agent sent it (Herdr Core `<hc>`, Claude Code teammate and cross-session
 * messages, T3 Code, Orca). The core reads who sent it (`session::sent_by`)
 * and gives it as `message.sentBy`; a turn counts as an agent's only when
 * it is nothing but such messages.
 */

import type { AgentMessagePart, Message } from './types';

export type { AgentMessagePart, AgentMessageSource } from './types';

/**
 * The agent messages a user turn consists of, or null when a person wrote
 * it (or any part of it).
 */
export function agentMessageParts(message: Pick<Message, 'messageType' | 'sentBy'> | null | undefined): AgentMessagePart[] | null {
	if (message?.messageType !== 'User') return null;
	const parts = message.sentBy;
	return Array.isArray(parts) && parts.length > 0 ? parts : null;
}

/** The senders of a turn's parts, each once, in order. */
export function agentMessageSenders(parts: AgentMessagePart[]): string[] {
	return [...new Set(parts.map((p) => p.from))];
}
