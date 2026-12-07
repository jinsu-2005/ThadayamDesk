import { isTauriRuntime } from '@/api/client';

async function getWindowSafe() {
  if (!isTauriRuntime()) return null;
  try {
    const mod = await import('@tauri-apps/api/window');
    return mod.getCurrentWindow();
  } catch {
    return null;
  }
}

export async function minimizeAppWindow(): Promise<void> {
  const win = await getWindowSafe();
  if (win) {
    await win.minimize();
  }
}

export async function toggleMaximizeAppWindow(): Promise<boolean> {
  const win = await getWindowSafe();
  if (!win) return false;
  await win.toggleMaximize();
  return win.isMaximized();
}

export async function closeAppWindow(): Promise<void> {
  const win = await getWindowSafe();
  if (win) {
    await win.close();
  }
}

export async function isAppWindowMaximized(): Promise<boolean> {
  const win = await getWindowSafe();
  if (!win) return false;
  try {
    return await win.isMaximized();
  } catch {
    return false;
  }
}

export function subscribeAppWindowMaximized(onChange: (maximized: boolean) => void): () => void {
  if (!isTauriRuntime()) return () => undefined;
  let unlisten: (() => void) | null = null;
  let disposed = false;

  void (async () => {
    const win = await getWindowSafe();
    if (!win || disposed) return;
    try {
      onChange(await win.isMaximized());
      const off = await win.onResized(async () => {
        if (!disposed) {
          onChange(await win.isMaximized());
        }
      });
      if (disposed) {
        off();
      } else {
        unlisten = off;
      }
    } catch {
      // Ignore if window events unavailable
    }
  })();

  return () => {
    disposed = true;
    if (unlisten) unlisten();
  };
}
