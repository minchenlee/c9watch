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

let pending: Promise<void> | null = null;

/** Runs the check again: each harness's `--version` probe and a record scan. */
export function refreshHarnessDoctor(): Promise<void> {
	if (pending) return pending;
	harnessDoctorChecking.set(true);
	pending = getHarnessDoctor()
		.then((report) => {
			harnessDoctor.set(report);
			harnessDoctorError.set(null);
		})
		.catch((err) => harnessDoctorError.set(String(err)))
		.finally(() => {
			harnessDoctorChecking.set(false);
			pending = null;
		});
	return pending;
}

let loaded = false;
/** The first check of this app run; later calls reuse it. */
export function loadHarnessDoctor(): void {
	if (loaded) return;
	loaded = true;
	void refreshHarnessDoctor();
}
