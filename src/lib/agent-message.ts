/**
 * Input an agent's transcript records as a user turn although another
 * agent sent it. The tools that pass messages between agents type the
 * text into the recipient's input, wrapped in a block that names the
 * sender:
 *
 * - Herdr Core (`hc send`): `<hc from="t7 review">…</hc>`. The address
 *   comes first, the terminal's name after it when it has one.
 * - Claude Code agent teams: `<teammate-message teammate_id="…">…</teammate-message>`.
 * - Claude Code cross-session messages:
 *   `<cross-session-message from-name="…" from-session="…">…</cross-session-message>`.
 *
 * Claude Code may wrap pasted input in `<pasted_content id="…">`.
 *
 * A turn counts as an agent's only when it is nothing but such blocks: a
 * person who quotes a block in their own message is still the author.
 *
 * Pure (no imports), so scripts/test-agent-message.mjs can run it directly.
 */

export type AgentMessageSource = 'herdrCore' | 'teammate' | 'crossSession';

export interface AgentMessagePart {
	/** The sender as the record names it: a terminal or teammate name, else an address or ID. */
	from: string;
	/** Herdr Core only: the sender's terminal address (`t7`, `box/t7`). */
	address?: string;
	source: AgentMessageSource;
	/** The message text, without the wrapper. */
	body: string;
}

const BLOCKS: { tag: string; source: AgentMessageSource }[] = [
	{ tag: 'hc', source: 'herdrCore' },
	{ tag: 'teammate-message', source: 'teammate' },
	{ tag: 'cross-session-message', source: 'crossSession' }
];

function attribute(attributes: string, name: string): string | undefined {
	const match = new RegExp(`(?:^|\\s)${name}="([^"]*)"`).exec(attributes);
	const value = match?.[1].trim();
	return value ? value : undefined;
}

/** A Herdr Core terminal address, also on another machine (`box/t7`). */
function isAddress(word: string): boolean {
	return /^(?:[^\s/]+\/)?t\d+[a-z]*$/.test(word);
}

function sender(source: AgentMessageSource, attributes: string): Pick<AgentMessagePart, 'from' | 'address'> | null {
	if (source === 'herdrCore') {
		const from = attribute(attributes, 'from');
		if (!from) return null;
		const [address, ...name] = from.split(/\s+/);
		if (!isAddress(address)) return null;
		return { from: name.join(' ') || address, address };
	}
	const from =
		source === 'teammate'
			? attribute(attributes, 'teammate_id')
			: (attribute(attributes, 'from-name') ?? attribute(attributes, 'from') ?? attribute(attributes, 'from-session'));
	return from ? { from } : null;
}

/**
 * The agent messages a user turn consists of, or null when a person wrote
 * it (or any part of it).
 */
export function parseAgentMessage(content: string | null | undefined): AgentMessagePart[] | null {
	if (!content || !content.includes('<')) return null;
	// Unwrap pasted input: the block is what was pasted.
	let rest = content.replace(/<\/?pasted_content(?:\s[^>]*)?>/g, '').trim();
	const parts: AgentMessagePart[] = [];
	while (rest.length > 0) {
		const open = /^<([a-z-]+)(\s[^>]*)?>/.exec(rest);
		const block = open && BLOCKS.find((b) => b.tag === open[1]);
		if (!open || !block) return null;
		const close = `</${block.tag}>`;
		const end = rest.indexOf(close, open[0].length);
		if (end < 0) return null;
		const from = sender(block.source, open[2] ?? '');
		if (!from) return null;
		parts.push({ ...from, source: block.source, body: rest.slice(open[0].length, end).trim() });
		rest = rest.slice(end + close.length).trim();
	}
	return parts.length > 0 ? parts : null;
}

/** The senders of a turn's parts, each once, in order. */
export function agentMessageSenders(parts: AgentMessagePart[]): string[] {
	return [...new Set(parts.map((p) => p.from))];
}
