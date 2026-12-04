import { writable } from 'svelte/store';
import { getHarnessDoctor } from '$lib/api';
import type { HarnessDoctorReport } from '$lib/types';

/** The last `c9watch doctor` report (roadmap M2); `null` until one is read
 * or where the data source has none. */
export const harnessDoctor = writable<HarnessDoctorReport | null>(null);
/** Why the last check failed, or null. */
export const harnessDoctorError = writable<string | null>(null);
/** A check is running. */
export const harnessDoctorChecking = writable(false);

/** How often the Monitor asks again. The desktop answers from its copy
 * until that is 6 hours old, so the checks run at most every 6 hours unless
 * Settings › About asks for them. */
export const HARNESS_RECHECK_MS = 60 * 60 * 1000;

let pending: Promise<void> | null = null;
let pendingForced = false;

/**
 * Reads the report. `force` runs each harness's `--version` probe and the
 * record scan again (Settings › About, "Check now"); otherwise the desktop
 * may answer from its copy. Never blocks the caller: the checks run on a
 * desktop worker thread.
 */
export function refreshHarnessDoctor(force = false): Promise<void> {
	if (pending && (pendingForced || !force)) return pending;
	harnessDoctorChecking.set(true);
	pendingForced = force;
	const request = getHarnessDoctor(force)
		.then((report) => {
			harnessDoctor.set(report);
			harnessDoctorError.set(null);
		})
		.catch((err) => harnessDoctorError.set(String(err)))
		.finally(() => {
			if (pending === request) {
				harnessDoctorChecking.set(false);
				pending = null;
				pendingForced = false;
			}
		});
	pending = request;
	return request;
}

let started = false;
/** Starts the checks when the app loads, then reads again every hour.
 * Later calls do nothing. */
export function loadHarnessDoctor(): void {
	if (started) return;
	started = true;
	void refreshHarnessDoctor();
	if (typeof window !== 'undefined') window.setInterval(() => void refreshHarnessDoctor(), HARNESS_RECHECK_MS);
}
