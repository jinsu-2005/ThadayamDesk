import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import type { AppError } from '@contracts/errors';
import type { IpcCommandName, IpcCommandSpec } from '@contracts/ipc';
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

export async function pickEvidenceFolderNative(): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  try {
    const dialog = await import('@tauri-apps/plugin-dialog');
    const selected = await dialog.open({
      directory: true,
      multiple: false,
      title: 'Select Read-Only Evidence Folder',
    });
    return typeof selected === 'string' ? selected : null;
  } catch {
    return null;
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
