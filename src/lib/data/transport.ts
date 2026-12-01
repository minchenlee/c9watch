/** One request interface over the three data sources: the desktop app's
 * commands, the remote WebSocket, and demo data. `api.ts` is the typed side. */
export interface RequestOptions { onProgress?: (progress: { bytesRead: number; bytesTotal: number }) => void }
export interface Transport {
    request(method: string, params: any, options?: RequestOptions): Promise<any>;
}
