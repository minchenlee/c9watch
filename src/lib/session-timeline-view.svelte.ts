/**
 * State of the expanded card's Conversation / Timeline switch, shared by the
 * switch's tabs (the side column's first row), the timeline pane and the
 * inspector in the side column.
 *
 * The timeline reads no data of its own: it maps the activity the expanded
 * card already holds from the one activity store (`$lib/stores/activity`),
 * under that store's read policy (nothing in the narrow layout, where the
 * card reads nothing). A session without activity events (Cursor, Pi,
 * OpenCode, remote clients, no records) has no Timeline tab at all.
 */

import { untrack } from 'svelte';
import { SvelteMap } from 'svelte/reactivity';
import { sessionKeyOf } from '$lib/provider';
import { SessionStatus, type Session, type SessionActivity } from '$lib/types';
import {
	inspectTimelineEvent,
	timelineFromActivity,
	type InspectorTabId,
	type TimelineEvent,
	type TimelineInspectorModel
} from '$lib/timeline';

export type PreviewView = 'conversation' | 'timeline';

/** Chosen view per session, kept while the app runs (as in the reference). */
const viewBySession = new SvelteMap<string, PreviewView>();

export class SessionTimelineView {
	#key: string;
	#live: boolean;

	/** The inspector's open tab. */
	inspectorTab = $state<InspectorTabId>('summary');
	/** The event the inspector shows. */
	inspected = $state.raw<TimelineEvent | null>(null);
	/** Mapped events of the open session. */
	events: TimelineEvent[];
	/** The Timeline tab exists. */
	available: boolean;
	/** The tab is shown: not during a subagent preview. */
	switchable: boolean;
	view: PreviewView;
	/** The timeline replaces the conversation. */
	open: boolean;
	errorCount: number;
	/** What the agent did: every event but turns and waits. */
	callCount: number;
	model: TimelineInspectorModel | null;

	/**
	 * @param session the open card's session
	 * @param activity that session's activity, as the card holds it (`null`: none)
	 * @param previewing a subagent preview replaces the conversation area
	 */
	constructor(session: () => Session, activity: () => SessionActivity | null, previewing: () => boolean) {
		this.#key = $derived(sessionKeyOf(session()));
		this.#live = $derived(session().status === SessionStatus.Working);
		this.events = $derived(timelineFromActivity(activity(), { live: this.#live }).events);
		this.available = $derived(this.events.length > 0);
		this.switchable = $derived(this.available && !previewing());
		this.view = $derived(viewBySession.get(this.#key) ?? 'conversation');
		this.open = $derived(this.switchable && this.view === 'timeline');
		this.callCount = $derived(
			this.events.filter((event) => event.category !== 'conversation' && event.category !== 'wait').length
		);
		this.errorCount = $derived(this.events.filter((event) => event.status === 'error').length);
		this.model = $derived(this.inspected ? inspectTimelineEvent(this.inspected) : null);
	}

	select(view: PreviewView): void {
		viewBySession.set(this.#key, view);
	}

	/** Called from the timeline's effect: reads nothing reactively. */
	inspect(event: TimelineEvent | null): void {
		untrack(() => {
			if (event?.id !== this.inspected?.id) this.inspectorTab = 'summary';
			this.inspected = event;
		});
	}
}
