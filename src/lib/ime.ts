/**
 * True while an input method composes text (Zhuyin, Pinyin, Kana): Enter and
 * Escape then answer the candidate window, not the app. WebKit sends the last
 * key after the composition ended, marked only by key code 229.
 */
export function isComposing(event: Pick<KeyboardEvent, 'isComposing' | 'keyCode'>): boolean {
	return event.isComposing || event.keyCode === 229;
}
