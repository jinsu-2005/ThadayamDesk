import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import type { AppError } from '@contracts/errors';
import type { IpcCommandName, IpcCommandSpec } from '@contracts/ipc';
import type {
  AppUpdateProgressEvent,
  ChatStreamChunkEvent,
  LlmPullProgressEvent,
} from '@contracts/llm';
import { mockBackend } from './mockBackend';

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export function normalizeAppError(err: unknown): AppError {
  if (err && typeof err === 'object' && 'code' in err && 'message' in err) {
    return err as AppError;
  }
  if (typeof err === 'string') {
    try {
      const parsed = JSON.parse(err) as unknown;
      if (parsed && typeof parsed === 'object' && 'code' in parsed && 'message' in parsed) {
        return parsed as AppError;
      }
    } catch {
      // Plain error string from Tauri
    }
    return { code: 'INTERNAL_ERROR', message: err };
  }
  if (err instanceof Error) {
    return { code: 'INTERNAL_ERROR', message: err.message };
  }
  return { code: 'INTERNAL_ERROR', message: 'An unexpected local error occurred.' };
}

export async function invokeIpc<K extends IpcCommandName>(
  cmd: K,
  args: IpcCommandSpec[K]['req'],
): Promise<IpcCommandSpec[K]['res']> {
  if (isTauriRuntime()) {
    try {
      return await tauriInvoke<IpcCommandSpec[K]['res']>(cmd, args as Record<string, unknown>);
    } catch (err) {
      throw normalizeAppError(err);
    }
  }
  try {
    return await mockBackend.invoke(cmd, args);
  } catch (err) {
    throw normalizeAppError(err);
  }
}

export async function pickDirectoryNative(title: string): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  try {
    const dialog = await import('@tauri-apps/plugin-dialog');
    const selected = await dialog.open({
      directory: true,
      multiple: false,
      title,
    });
    return typeof selected === 'string' ? selected : null;
  } catch {
    return null;
  }
}

export async function pickExecutableNative(title: string): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  try {
    const dialog = await import('@tauri-apps/plugin-dialog');
    const selected = await dialog.open({
      directory: false,
      multiple: false,
      title,
      filters: [{ name: 'Executable', extensions: ['exe'] }],
    });
    return typeof selected === 'string' ? selected : null;
  } catch {
    return null;
  }
}

export async function pickEvidenceFolderNative(): Promise<string | null> {
  return pickDirectoryNative('Select Read-Only Evidence Folder');
}

export function subscribeLlmPullProgress(
  onProgress: (ev: LlmPullProgressEvent) => void,
): () => void {
  if (!isTauriRuntime()) {
    return () => undefined;
  }
  let unlisten: (() => void) | null = null;
  let disposed = false;

  void (async () => {
    try {
      const { listen } = await import('@tauri-apps/api/event');
      const off = await listen<LlmPullProgressEvent>('llm_pull_progress', (event) => {
        if (!disposed) onProgress(event.payload);
      });
      if (disposed) {
        off();
      } else {
        unlisten = off;
      }
    } catch {
      // Ignore outside Tauri event runtime
    }
  })();

  return () => {
    disposed = true;
    if (unlisten) unlisten();
  };
}

export function subscribeChatStream(onChunk: (ev: ChatStreamChunkEvent) => void): () => void {
  if (!isTauriRuntime()) {
    return () => undefined;
  }
  let unlisten: (() => void) | null = null;
  let disposed = false;

  void (async () => {
    try {
      const { listen } = await import('@tauri-apps/api/event');
      const off = await listen<ChatStreamChunkEvent>('chat_stream_chunk', (event) => {
        if (!disposed) onChunk(event.payload);
      });
      if (disposed) {
        off();
      } else {
        unlisten = off;
      }
    } catch {
      // Ignore outside Tauri event runtime
    }
  })();

  return () => {
    disposed = true;
    if (unlisten) unlisten();
  };
}

export function subscribeAppUpdateProgress(
  onProgress: (ev: AppUpdateProgressEvent) => void,
): () => void {
  if (!isTauriRuntime()) {
    return () => undefined;
  }
  let unlisten: (() => void) | null = null;
  let disposed = false;

  void (async () => {
    try {
      const { listen } = await import('@tauri-apps/api/event');
      const off = await listen<AppUpdateProgressEvent>('app_update_progress', (event) => {
        if (!disposed) onProgress(event.payload);
      });
      if (disposed) {
        off();
      } else {
        unlisten = off;
      }
    } catch {
      // Ignore outside Tauri event runtime
    }
  })();

  return () => {
    disposed = true;
    if (unlisten) unlisten();
  };
}

export async function openExternalUrlSafe(url: string): Promise<void> {
  if (isTauriRuntime()) {
    await invokeIpc('app_open_external_url', { url });
  } else {
    window.open(url, '_blank', 'noopener,noreferrer');
  }
}

export interface ThadayamTestApi {
  invoke: <K extends IpcCommandName>(
    cmd: K,
    args: IpcCommandSpec[K]['req'],
  ) => Promise<IpcCommandSpec[K]['res']>;
  advanceInactivityMs: (ms: number) => void;
  resetMockBackend: () => void;
  getClockOffsetMs: () => number;
}

declare global {
  interface Window {
    __THADAYAM_TEST_API__?: ThadayamTestApi;
  }
}

export function installTestApiHook(): void {
  if (typeof window === 'undefined') return;
  window.__THADAYAM_TEST_API__ = {
    invoke: invokeIpc,
    advanceInactivityMs: (ms: number) => mockBackend.advanceInactivityMs(ms),
    resetMockBackend: () => mockBackend.reset(),
    getClockOffsetMs: () => mockBackend.getClockOffsetMs(),
  };
}

installTestApiHook();
