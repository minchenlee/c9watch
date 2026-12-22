/**
 * Svelte stores for session state management
 */

import { writable, derived, get } from 'svelte/store';
import { isPermissionGranted } from '$lib/data/platform';
import type { Session, Conversation } from '../../types';
import { SessionStatus } from '../../types';
import { isDemoMode } from '../../demo/mode';
import { wsClient, useWebSocket, getStoredConnection, isTauri } from '../../ws';
import { providerOf, providerSessionKey, resolveCodexHierarchy, sessionReturnKind, sessionKeyOf } from '../../provider';
import { initConversationProgressListener } from './conversation-loader';

/**
 * Store containing all active sessions
 */
export const sessions = writable<Session[]>([]);

/**
 * False until the first session list arrives from the backend (or demo).
 * Until then an empty `sessions` means "still scanning", not "none found",
 * so the Monitor shows scan progress instead of its empty state.
 */
export const sessionsLoaded = writable(false);

/** Set the session list from a data source, marking the first scan done. */
export function applySessions(data: Session[]) {
	sessions.set(data);
	sessionsLoaded.set(true);
}

/**
 * Store containing the currently expanded provider-scoped session key.
 */
export const expandedSessionId = writable<string | null>(null);

/** Opens a listed session; a notification can outlive its session. */
function showSession(key: string) {
	if (get(sessions).some((session) => sessionKeyOf(session) === key)) expandedSessionId.set(key);
	else showInAppNotification('Session has ended', 'It is no longer on the Monitor. Its conversation is in History.');
}

/**
 * Store containing the conversation for the currently expanded session
 */
export const currentConversation = writable<Conversation | null>(null);

/**
 * Store for notification permission status
 */
export const notificationPermission = writable<'granted' | 'denied' | 'default'>('default');

/**
 * In-app toast notifications (for web clients without Notification API)
 */
export interface InAppNotification {
	id: number;
	title: string;
	body: string;
	action?: { label: string; run: () => void };
	durationMs: number;
}
export const inAppNotifications = writable<InAppNotification[]>([]);
let notifCounter = 0;

const notifTimers = new Map<number, ReturnType<typeof setTimeout>>();
/** The page's own title while a notification flashes in its place. */
let flashedTitle: { original: string; timer: ReturnType<typeof setTimeout> } | null = null;

function flashPageTitle(title: string) {
	const original = flashedTitle?.original ?? document.title;
	if (flashedTitle) clearTimeout(flashedTitle.timer);
	document.title = `🔔 ${title}`;
	flashedTitle = {
		original,
		timer: setTimeout(() => {
			document.title = original;
			flashedTitle = null;
		}, 3000)
	};
}

export function dismissNotification(id: number) {
	holdNotification(id);
	inAppNotifications.update((list) => list.filter((n) => n.id !== id));
}

/** Keeps a toast on screen (the pointer or the focus is on it). */
export function holdNotification(id: number) {
	clearTimeout(notifTimers.get(id));
	notifTimers.delete(id);
}

/** Lets a held toast go after its time. */
export function releaseNotification(id: number) {
	holdNotification(id);
	const shown = get(inAppNotifications).find((n) => n.id === id);
	if (shown) notifTimers.set(id, setTimeout(() => dismissNotification(id), shown.durationMs));
}

export function showInAppNotification(
	title: string,
	body: string,
	options: { action?: InAppNotification['action']; durationMs?: number } = {}
) {
	const id = ++notifCounter;
	inAppNotifications.update((list) => [...list, { id, title, body, action: options.action, durationMs: options.durationMs ?? 5000 }]);
	flashPageTitle(title);
	releaseNotification(id);
}

export const codexHierarchy = derived(sessions, resolveCodexHierarchy);

/** Normal Codex descendants flattened beneath the nearest visible root. */
export const codexSubagentsByParent = derived(codexHierarchy, ($hierarchy) => $hierarchy.subagentsByParent);

/** Visible parent used by child overlays, including flattened descendants. */
export const codexVisibleParentByChild = derived(codexSubagentsByParent, ($groups) => {
	const parents = new Map<string, string>();
	for (const [parentId, children] of $groups) {
		for (const child of children) parents.set(sessionKeyOf(child), parentId);
	}
	return parents;
});

/** IDs shown in monitor/popover; includes normal roots and promoted orphans. */
export const visibleTopLevelSessionIds = derived(codexHierarchy, ($hierarchy) => $hierarchy.topLevelIds);

/**
 * Derived store: sessions sorted by attention priority
 * Priority: NeedsAttention > WaitingForInput > Working > Connecting
 */
export const sortedSessions = derived(sessions, ($sessions) => {
	const priorityOrder: Record<SessionStatus, number> = {
		[SessionStatus.NeedsAttention]: 0,
		[SessionStatus.WaitingForInput]: 1,
		[SessionStatus.Working]: 2,
		[SessionStatus.Connecting]: 3
	};

	return [...$sessions].sort((a, b) => {
		const priorityA = priorityOrder[a.status] ?? 4;
		const priorityB = priorityOrder[b.status] ?? 4;
		if (priorityA !== priorityB) {
			return priorityA - priorityB;
		}
		return new Date(a.modified).getTime() - new Date(b.modified).getTime();
	});
});

/**
 * Derived store: count of sessions needing attention
 */
export const attentionCount = derived(sessions, ($sessions) => {
	return $sessions.filter(
		(s) => s.status === SessionStatus.NeedsAttention || s.status === SessionStatus.WaitingForInput
	).length;
});

export type AttentionReason = 'approval' | 'question' | 'attention';

export type AttentionReturnKind = ReturnType<typeof sessionReturnKind>;

export interface AttentionItem {
	key: string;
	session: Session;
	reason: AttentionReason;
	source: {
		provider: Session['provider'];
		surface: Session['surface'];
		health: Session['sourceHealth'];
		observedAt: string;
	};
	/**
	 * `native` selects the exact tty; `project` opens only the project;
	 * `application` activates only the app. `conversation` selects the
	 * exact provider-scoped conversation (also used for older payloads).
	 */
	returnKind: AttentionReturnKind;
}

/**
 * High-confidence attention inbox contract.
 *
 * Sessions are already provider-scoped by the backend, but keep the key
 * boundary here as a defensive UI invariant: a repeated observation must not
 * create a second actionable item, while same-ID sessions from different
 * providers remain distinct.
 */
function attentionTime(session: Session): number {
	const time = new Date(session.modified).getTime();
	// Empty or malformed timestamps sort as oldest so they can never win.
	return Number.isFinite(time) ? time : 0;
}

export const attentionInbox = derived(sessions, ($sessions) => {
	const seen = new Set<string>();
	// Sort a copy: never mutate the array owned by the sessions store.
	return [...$sessions]
		// Dedup across ALL observations first (newest wins), then keep the
		// winner only if it still needs attention. Otherwise an older
		// NeedsAttention record could shadow a newer resolved observation.
		.sort((a, b) => {
			const delta = attentionTime(b) - attentionTime(a);
			if (delta !== 0) return delta;
			if (sessionKeyOf(a) === sessionKeyOf(b)) return 0;
			return sessionKeyOf(a) < sessionKeyOf(b) ? -1 : 1;
		})
		.filter((session) => {
			const key = sessionKeyOf(session);
			if (seen.has(key)) return false;
			seen.add(key);
			return true;
		})
		.filter((session) => session.status === SessionStatus.NeedsAttention)
		.map((session): AttentionItem => {
			const pendingTool = session.pendingToolName?.toLowerCase() ?? '';
			const reason: AttentionReason = pendingTool.includes('question')
				? 'question'
				: pendingTool
					? 'approval'
					: 'attention';
			return {
				key: sessionKeyOf(session),
				session,
				reason,
				source: {
					provider: providerOf(session),
					surface: session.surface,
					health: session.sourceHealth,
					observedAt: session.modified
				},
				returnKind: sessionReturnKind(session)
			};
		});
});

/**
 * Initialize event listeners for backend updates.
 * Automatically chooses Tauri IPC events or WebSocket depending on environment.
 */
export async function initializeSessionListeners() {
	if (useWebSocket()) {
		await initWebSocketListeners();
	} else {
		await initTauriListeners();
	}
	await initConversationProgressListener();
}

// ── WebSocket mode ──────────────────────────────────────────────────

async function initWebSocketListeners() {
	// ConnectionScreen may have connected already (pairing); otherwise use
	// the stored host and token.
	if (!wsClient.isConnected) {
		const stored = getStoredConnection();
		if (!stored) {
			console.warn('[ws] Not paired with a desktop');
			return;
		}
		try {
			await wsClient.connect(stored.host, { token: stored.token });
		} catch (e) {
			console.error('[ws] Failed to connect:', e);
			return;
		}
	}

	wsClient.on('sessionsUpdated', (data: Session[]) => {
		if (!get(isDemoMode)) {
			applySessions(data);
		}
	});

	wsClient.on('notification', (data: { title: string; body?: string; alertText?: string; sessionId: string; sessionKey?: string; provider?: Session['provider']; pid: number }) => {
		if (get(isDemoMode)) return;
		// Without conversation access `body` is withheld; an alert still
		// carries its line in `alertText`.
		const key = data.sessionKey ?? providerSessionKey(data.provider, data.sessionId);
		showInAppNotification(data.title, data.body ?? data.alertText ?? '', {
			action: { label: 'Show', run: () => showSession(key) }
		});
	});
}

// ── Tauri IPC mode ──────────────────────────────────────────────────

// A hidden window (the popover, or a closed or hidden main window) holds the
// latest payload instead of applying it: applying re-renders every card and
// makes store subscribers re-query the backend. It is applied when the window
// becomes visible again.
let heldSessions: Session[] | null = null;

async function initTauriListeners() {
	document.addEventListener('visibilitychange', () => {
		if (!document.hidden && heldSessions) {
			applySessions(heldSessions);
			heldSessions = null;
		}
	});

	const { watchSessions } = await import('../live');
	await watchSessions((data) => {
		if (get(isDemoMode)) return;
		if (document.hidden) {
			heldSessions = data;
		} else {
			heldSessions = null;
			applySessions(data);
		}
	});
}

/**
 * Check if notification permission is granted
 */
export async function checkNotificationPermission() {
	if (isTauri()) {
		try {
			const granted = await isPermissionGranted();
			notificationPermission.set(granted ? 'granted' : 'default');
			return granted;
		} catch (error) {
			console.error('[notification] Failed to check permission:', error);
			notificationPermission.set('default');
			return false;
		}
	}
	// Web: in-app notifications always available (no permission needed)
	notificationPermission.set('granted');
	return true;
}
