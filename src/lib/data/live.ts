/** Live data for the desktop app: one snapshot, then the backend polling
 * loop's change events (`sessions-updated`, `diagnostic-update`). */
import type { DetectionDiagnostics, Session } from '../types';

export type Unsubscribe = () => void;
type Native<T> = (apply: (value: T) => void) => Promise<() => void>;
const SNAPSHOT_TIMEOUT_MS = 3000;

/** Native events are change-only, so install the listener, then read one
 * snapshot. Events that arrive during the read are buffered and applied after
 * it, in order, so the snapshot never replaces a newer value. A read that
 * does not settle in time flushes the buffer and its late result is ignored.
 * Stopping cancels the listener, timer and buffer. */
export function snapshotThenEvents<T>(native: Native<T>, apply: (value: T) => void, snapshot: () => Promise<T | null>): Unsubscribe {
    let live = true;
    let buffered: T[] | null = [];
    let timer: ReturnType<typeof setTimeout> | null = null;
    let unlisten: (() => void) | null = null;
    const deliver = (value: T) => { if (live) apply(value); };
    const flush = (value?: T | null) => {
        if (!live || !buffered) return;
        if (timer) clearTimeout(timer);
        timer = null;
        const queued = buffered; buffered = null;
        if (value) deliver(value);
        queued.forEach(deliver);
    };
    native(value => { if (!live) return; if (buffered) buffered.push(value); else deliver(value); }).then(stop => {
        if (!live) { stop(); return; }
        unlisten = stop;
        timer = setTimeout(() => flush(), SNAPSHOT_TIMEOUT_MS);
        Promise.resolve().then(snapshot).then(value => flush(value), () => flush());
    }, () => flush());
    return () => {
        live = false; buffered = null;
        if (timer) clearTimeout(timer);
        timer = null;
        try { unlisten?.(); } catch {}
        unlisten = null;
    };
}

/** Demo mode swaps the data source. Restart on each demo toggle: the new run
 * reads a fresh snapshot, which matters because native events only carry
 * changes, and turning demo off clears the store. */
async function restartOnDemoToggle(start: (demo: boolean) => Unsubscribe): Promise<Unsubscribe> {
    const { isDemoMode } = await import('./demo/mode');
    let stop: Unsubscribe | null = null;
    let last: boolean | undefined;
    const unsubscribe = isDemoMode.subscribe(demo => {
        if (demo === last) return;
        last = demo;
        stop?.(); stop = start(demo);
    });
    return () => { unsubscribe(); stop?.(); stop = null; };
}

export async function watchSessions(apply: (sessions: Session[]) => void): Promise<Unsubscribe> {
    const [{ request }, { listenSessions }] = await Promise.all([import('./client'), import('./tauri-bridge')]);
    return restartOnDemoToggle(() => snapshotThenEvents(listenSessions, apply, async () => (await request('session.views')).sessions));
}
/** Demo diagnostics are one read; there are no native events to apply over them. */
export async function watchDiagnostics(apply: (d: DetectionDiagnostics) => void): Promise<Unsubscribe> {
    const [{ request }, { listenDiagnostics }, { useWebSocket }] = await Promise.all([import('./client'), import('./tauri-bridge'), import('../ws')]);
    return restartOnDemoToggle(demo => useWebSocket() && !demo ? () => {} : snapshotThenEvents(demo ? async () => () => {} : listenDiagnostics, apply, () => request('diag.detection')));
}
