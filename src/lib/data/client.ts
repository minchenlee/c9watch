import { get } from 'svelte/store';
import { isDemoMode } from '../demo/mode';
import { useWebSocket } from '../ws';
import { tauriTransport } from './tauri-bridge';
import { legacyTransport } from './ws-legacy';
import { demoTransport } from './demo';
import type { Transport } from './transport';
export function transport(): Transport {
    if (get(isDemoMode)) return demoTransport;
    return useWebSocket() ? legacyTransport : tauriTransport;
}
export function request(method: string, params: unknown = {}) {
    return transport().request(method, params);
}
