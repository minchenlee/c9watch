/** Arrow-key movement between cards, by where they are on screen. */

export interface Box {
	left: number;
	top: number;
	right: number;
	bottom: number;
}

export type Direction = 'up' | 'down' | 'left' | 'right';

/**
 * Index of the box to move to from `boxes[from]`, or -1 when there is none
 * that way. The nearest one in the direction wins; being out of line counts
 * more than being far, so a column is walked before jumping to the next.
 */
export function nextBox(boxes: readonly Box[], from: number, direction: Direction): number {
	const start = boxes[from];
	if (!start) return -1;
	const vertical = direction === 'up' || direction === 'down';
	const sign = direction === 'down' || direction === 'right' ? 1 : -1;
	const mid = (box: Box, horizontal: boolean) => (horizontal ? (box.left + box.right) / 2 : (box.top + box.bottom) / 2);
	let best = -1;
	let bestScore = Infinity;
	boxes.forEach((box, index) => {
		if (index === from) return;
		const ahead = (mid(box, !vertical) - mid(start, !vertical)) * sign;
		if (ahead <= 1) return;
		const gap = vertical
			? Math.max(0, box.left - start.right, start.left - box.right)
			: Math.max(0, box.top - start.bottom, start.top - box.bottom);
		const offset = Math.abs(mid(box, vertical) - mid(start, vertical));
		// Left and right stay in the row: a card far below is not "to the right".
		if (!vertical && gap > 0) return;
		const score = ahead + gap * 4 + offset * 0.5;
		if (score < bestScore) {
			bestScore = score;
			best = index;
		}
	});
	return best;
}
