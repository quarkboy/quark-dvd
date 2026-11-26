/** Active `QuarkClient` singleton (Tauri IPC in desktop mode, mock client in browser preview). */

import { isTauri, type QuarkClient } from "./client";
import { mockClient } from "./mockClient";
import { tauriClient } from "./tauriClient";

export const quark: QuarkClient = isTauri() ? tauriClient : mockClient;

export { isTauri, type QuarkClient };
export * from "./types";
