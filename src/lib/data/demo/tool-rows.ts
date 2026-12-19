/**
 * Tool rows for demo and test data, which no core reads: each use row
 * carries the call the core would read from it (`session::tool_calls`) and
 * each result the call it pairs with. `scripts/test-tool-rows-data.mjs`
 * compares them with what the core reads from the same rows.
 */

import type { Message, ToolCallInfo } from '../../types';

export type DemoCall = Omit<ToolCallInfo, 'pairKey' | 'answered'> & { pairKey?: string };

/** A tool use row with its call; it pairs by `pairKey`, else by call id. */
export function toolUseRow(base: Omit<Message, 'messageType' | 'toolCall'>, call: DemoCall): Message {
	return {
		...base,
		messageType: 'ToolUse',
		toolCall: { ...call, pairKey: call.pairKey ?? call.callId ?? '', answered: false }
	};
}

/**
 * The result row of `use`, which it marks answered, and failed when the
 * result is an error or `failed` says so (a non-zero exit, a Pi failure).
 */
export function toolResultRow(
	use: Message,
	base: Omit<Message, 'messageType' | 'toolResult'>,
	extra: { output?: string; failed?: boolean } = {}
): Message {
	const call = use.toolCall;
	if (call) {
		call.answered = true;
		if (base.isError || extra.failed) call.failed = true;
	}
	return {
		...base,
		messageType: 'ToolResult',
		toolResult: {
			...(call?.callId ? { callId: call.callId } : {}),
			...(call ? { pairKey: call.pairKey } : {}),
			...(base.isError ? { isError: true } : {}),
			...(extra.output !== undefined ? { output: extra.output } : {})
		}
	};
}
