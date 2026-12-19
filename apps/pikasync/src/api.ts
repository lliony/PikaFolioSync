import { invoke } from '@tauri-apps/api/core';
import { getCurrentWebview } from '@tauri-apps/api/webview';

export type Destination = 'phone' | 'computer';
export type Selection = 'files' | 'folders' | { drop: string[] };
export interface FileList {
  items: { name: string; size: number }[];
  skipped: Record<string, number>;
}

export interface Service {
  address: string;
  url: string;
  qr?: string;
  fingerprint: string;
  pin: string;
  seconds: number;
  port_fallback: boolean;
  peer_list: { name: string; address: string }[];
  code: string;
  name: string;
  approved: boolean;
  download: boolean;
  secure: boolean;
  sending: boolean;
  outgoing: boolean;
  outgoing_address?: string;
  message: string;
  progress: [number, number];
  history: string[];
}

export interface State {
  config: { device_name: string; receive_dir: string; last_ip: string | null };
  interfaces: string[];
  issue: string | null;
  service: Service | null;
  revision: number;
  counts: Record<Destination, number>;
  lists: Record<Destination, FileList>;
}

export const api = {
  async state(previous?: State): Promise<State> {
    const result = await invoke<State>('get_state', { revision: previous?.revision });
    if (!result.lists && previous) result.lists = previous.lists;
    return result;
  },
  refresh: () => invoke<void>('refresh_interfaces'),
  configure: (data: { ip?: string; deviceName?: string }) => invoke<void>('configure', data),
  changeDir: () => invoke<void>('change_receive_dir'),
  openDir: () => invoke<void>('open_receive_dir'),
  rotate: () => invoke<void>('refresh_qr'),
  approve: (code: string, bidirectional: boolean) => invoke<void>('approve', { code, bidirectional }),
  reject: (code: string) => invoke<void>('reject', { code }),
  disconnect: () => invoke<void>('disconnect'),
  add: (destination: Destination, selection: Selection) =>
    invoke<void>('add_files', { destination, selection }),
  remove: (destination: Destination, name?: string) =>
    invoke<void>('remove_files', { destination, name }),
  send: (address: string, fingerprint: string, disconnectCode?: string) =>
    invoke<void>('send_files', { address, fingerprint, disconnectCode }),
  updaterConfigured: () => invoke<boolean>('updater_configured'),
};

export function listenForDrops(hover: (area: Destination | null) => void,
  drop: (area: Destination, selection: Selection) => void) {
  return getCurrentWebview().onDragDropEvent(({ payload }) => {
    if (payload.type === 'leave') return hover(null);
    const { x, y } = payload.position.toLogical(window.devicePixelRatio);
    const area = document.elementFromPoint(x, y)?.closest('[data-zone="computer"]') ? 'computer' : 'phone';
    if (payload.type === 'drop') {
      hover(null);
      drop(area, { drop: payload.paths });
    } else {
      hover(area);
    }
  });
}
