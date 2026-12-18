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
 * Two tools mark the text without a block. Both formats are read from the
 * tool's source and were not checked against a real record:
 *
 * - T3 Code puts a note before the text:
 *   `[T3 Code: the agent in T3 thread "<id>" sent this message, not the user.]`
 *   (also for a scheduled task, and for its tools in general).
 * - Orca starts a worker with a brief that begins
 *   `You are working inside Orca, a multi-agent IDE.` and holds the task
 *   after `=== TASK ===`.
 *
 * A turn counts as an agent's only when it is nothing but such blocks: a
 * person who quotes a block in their own message is still the author.
 *
 * Pure (no imports), so scripts/test-agent-message.mjs can run it directly.
 */

export type AgentMessageSource = 'herdrCore' | 'teammate' | 'crossSession' | 't3Code' | 'orca';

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

const T3_NOTES: { pattern: RegExp; from: (match: RegExpExecArray) => string }[] = [
	{
		pattern: /^\[T3 Code: the agent in T3 thread "([^"]+)"(?: on linked environment "[^"]+")? sent this message, not the user\.\]/,
		from: (m) => m[1]
	},
	{
		pattern: /^\[T3 Code: scheduled task "([^"]+)" sent this prompt, not the user typing in this chat\.\]/,
		from: (m) => `scheduled task ${m[1]}`
	},
	{
		pattern: /^\[T3 Code: this message came through T3 Code's tools, not from the user typing in this chat\.\]/,
		from: () => 'T3 Code'
	}
];

/** Bounded: a long run of unclosed tags must not make the match slow. */
const PASTE_TAG = /<\/?pasted_content(?:\s[^<>]{0,200})?>/g;

const ORCA_LEAD = 'Please carry out this task from my Orca coordinator by following the brief I pasted below.';
const ORCA_BRIEF = 'You are working inside Orca, a multi-agent IDE.';
const ORCA_TASK = '=== TASK ===';

/** A turn T3 Code or Orca marked as an agent's, which has no block around it. */
function markedTurn(content: string): AgentMessagePart[] | null {
	const text = content.trim();
	for (const note of T3_NOTES) {
		const match = note.pattern.exec(text);
		if (match) return [{ from: note.from(match), source: 't3Code', body: text.slice(match[0].length).trim() }];
	}
	let brief = text.startsWith(ORCA_LEAD) ? text.slice(ORCA_LEAD.length) : text;
	if (!brief.includes(ORCA_BRIEF)) return null;
	brief = brief.replace(PASTE_TAG, '').trim();
	// Orca's own brief always holds the task marker: a person who only starts with the sentence wrote the turn.
	if (!brief.startsWith(ORCA_BRIEF) || !brief.includes(ORCA_TASK)) return null;
	const coordinator = /^Your coordinator's Orca session ID is: (\S+)$/m.exec(brief);
	const task = brief.indexOf(ORCA_TASK);
	return [
		{
			from: coordinator?.[1] ?? 'Orca coordinator',
			source: 'orca',
			body: (task < 0 ? brief : brief.slice(task + ORCA_TASK.length)).trim()
		}
	];
}

/**
 * The agent messages a user turn consists of, or null when a person wrote
 * it (or any part of it).
 */
export function parseAgentMessage(content: string | null | undefined): AgentMessagePart[] | null {
	if (!content) return null;
	const known = parsed.get(content);
	if (known !== undefined) return known;
	const parts = parse(content);
	if (parsed.size >= 500) parsed.clear();
	parsed.set(content, parts);
	return parts;
}

/** The views ask about the same turn several times per render. */
const parsed = new Map<string, AgentMessagePart[] | null>();

function parse(content: string): AgentMessagePart[] | null {
	const marked = markedTurn(content);
	if (marked) return marked;
	if (!content.includes('<')) return null;
	// Unwrap pasted input: the block is what was pasted.
	let rest = content.replace(PASTE_TAG, '').trim();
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
