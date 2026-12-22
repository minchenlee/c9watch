/**
 * The matching rules of c9watch's find boxes (Monitor, History). A query is
 * matched as a phrase in any field, or as separate words that may each be in
 * a different field: "api oauth" finds an OAuth session of `api-server`.
 */

export interface MatchOptions {
	caseSensitive?: boolean;
	wholeWord?: boolean;
}

const isWordChar = (char: string) => /[\p{L}\p{N}]/u.test(char);

export function queryTerms(query: string): string[] {
	return query.trim().split(/\s+/).filter(Boolean);
}

export function phraseMatch(haystack: string, needle: string, options: MatchOptions = {}): boolean {
	if (!needle) return false;
	const text = options.caseSensitive ? haystack : haystack.toLowerCase();
	const wanted = options.caseSensitive ? needle : needle.toLowerCase();
	if (!options.wholeWord) return text.includes(wanted);
	for (let at = text.indexOf(wanted); at >= 0; at = text.indexOf(wanted, at + 1)) {
		const before = text.charAt(at - 1);
		const after = text.charAt(at + wanted.length);
		if (!(before && isWordChar(before)) && !(after && isWordChar(after))) return true;
	}
	return false;
}

/** True when the phrase is in one field, or every word is in some field. An empty query matches. */
export function matchesQuery(
	fields: ReadonlyArray<string | null | undefined>,
	query: string,
	options: MatchOptions = {}
): boolean {
	const phrase = query.trim();
	if (!phrase) return true;
	const texts = fields.filter((field): field is string => !!field);
	if (texts.some((text) => phraseMatch(text, phrase, options))) return true;
	return queryTerms(phrase).every((term) => texts.some((text) => phraseMatch(text, term, options)));
}

const escapeRegExp = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/** The parts of `text` to mark: the phrase where it occurs, else each word. */
export function markParts(text: string, query: string, options: MatchOptions = {}): { text: string; hit: boolean }[] {
	const phrase = query.trim();
	if (!phrase || !text) return [{ text, hit: false }];
	const wanted = phraseMatch(text, phrase, options) ? [phrase] : queryTerms(phrase).sort((a, b) => b.length - a.length);
	const pattern = new RegExp(wanted.map(escapeRegExp).join('|'), options.caseSensitive ? 'g' : 'gi');
	const parts: { text: string; hit: boolean }[] = [];
	let last = 0;
	for (const found of text.matchAll(pattern)) {
		const at = found.index ?? 0;
		const end = at + found[0].length;
		if (options.wholeWord) {
			const before = text.charAt(at - 1);
			const after = text.charAt(end);
			if ((before && isWordChar(before)) || (after && isWordChar(after))) continue;
		}
		if (at > last) parts.push({ text: text.slice(last, at), hit: false });
		parts.push({ text: found[0], hit: true });
		last = end;
	}
	if (last < text.length) parts.push({ text: text.slice(last), hit: false });
	return parts;
}
