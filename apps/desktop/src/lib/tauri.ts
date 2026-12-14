import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openDialog } from "@tauri-apps/plugin-dialog";

export interface TauriAppInfo {
  daemon_url: string;
  embedded_daemon: boolean;
  version: string;
  minimize_to_tray: boolean;
}

export function isTauriEnv(): boolean {
  return (
    typeof window !== "undefined" &&
    ("__TAURI_INTERNALS__" in window || "__TAURI__" in window)
  );
}

export async function getDaemonUrl(): Promise<string> {
  if (isTauriEnv()) {
    try {
      const url = await invoke<string>("get_daemon_url");
      if (url) return url;
    } catch {
      // Fall through to default
    }
  }
  const envUrl = import.meta.env.VITE_CASE_DAEMON_URL as string | undefined;
  return envUrl || "http://127.0.0.1:11435";
}

export async function getAppInfo(): Promise<TauriAppInfo> {
  if (isTauriEnv()) {
    try {
      return await invoke<TauriAppInfo>("get_app_info");
    } catch {
      // Fall through
    }
  }
  const url = await getDaemonUrl();
  return {
    daemon_url: url,
    embedded_daemon: false,
    version: "0.1.0",
    minimize_to_tray: true,
  };
}

export async function setMinimizeToTrayNative(enabled: boolean): Promise<void> {
  if (!isTauriEnv()) return;
  try {
    await invoke("set_minimize_to_tray", { enabled });
  } catch {
    // ignore in dev preview
  }
}

export async function syncTrayStatus(
  modelName: string | null,
  ramLabel: string | null
): Promise<void> {
  if (!isTauriEnv()) return;
  try {
    await invoke("sync_tray_status", {
      modelName,
      ramLabel,
    });
  } catch {
    // ignore
  }
}

export async function windowMinimize(): Promise<void> {
  if (!isTauriEnv()) return;
  try {
    await invoke("window_minimize");
  } catch {
    await getCurrentWindow().minimize();
  }
}

export async function windowToggleMaximize(): Promise<boolean> {
  if (!isTauriEnv()) return false;
  try {
    return await invoke<boolean>("window_toggle_maximize");
  } catch {
    const win = getCurrentWindow();
    const maximized = await win.isMaximized();
    if (maximized) {
      await win.unmaximize();
      return false;
    } else {
      await win.maximize();
      return true;
    }
  }
}

export async function windowIsMaximized(): Promise<boolean> {
  if (!isTauriEnv()) return false;
  try {
    return await invoke<boolean>("window_is_maximized");
  } catch {
    return getCurrentWindow().isMaximized();
  }
}

export async function windowCloseOrHide(): Promise<void> {
  if (!isTauriEnv()) return;
  try {
    await invoke("window_close_or_hide");
  } catch {
    await getCurrentWindow().hide();
  }
}

export async function startWindowDrag(): Promise<void> {
  if (!isTauriEnv()) return;
  try {
    await getCurrentWindow().startDragging();
  } catch {
    // data-tauri-drag-region handles dragging natively
  }
}

export async function quitAppNative(): Promise<void> {
  if (!isTauriEnv()) return;
  try {
    await invoke("quit_app");
  } catch {
    // ignore
  }
}

export async function pickGgufFile(title = "Select GGUF Model File"): Promise<string | null> {
  if (!isTauriEnv()) return null;
  const result = await openDialog({
    title,
    multiple: false,
    directory: false,
    filters: [{ name: "GGUF Models", extensions: ["gguf"] }],
  });
  return typeof result === "string" ? result : null;
}

export async function pickDirectory(
  title = "Select Model Storage Folder",
  defaultPath?: string
): Promise<string | null> {
  if (!isTauriEnv()) return null;
  const result = await openDialog({
    title,
    multiple: false,
    directory: true,
    defaultPath,
  });
  return typeof result === "string" ? result : null;
}
