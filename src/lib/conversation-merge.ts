import type { Conversation, Message } from './types';

function sameMessage(a: Message, b: Message): boolean {
	return (
		a.messageType === b.messageType &&
		a.timestamp === b.timestamp &&
		a.content === b.content &&
		JSON.stringify([a.toolCall, a.toolResult]) === JSON.stringify([b.toolCall, b.toolResult])
	);
}

/**
 * `next` with the message objects of `previous` where nothing changed, so a
 * refresh of an open conversation draws only what is new.
 */
export function keepUnchangedMessages(previous: Conversation | null | undefined, next: Conversation): Conversation {
	if (!previous || previous.sessionId !== next.sessionId || previous.provider !== next.provider) return next;
	return {
		...next,
		messages: next.messages.map((message, index) => {
			const old = previous.messages[index];
			return old && sameMessage(old, message) ? old : message;
		})
	};
}
