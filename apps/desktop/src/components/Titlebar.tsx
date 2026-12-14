import React, { useEffect, useState } from "react";
import {
  Minus,
  Square,
  Copy,
  X,
  Power,
  AlertTriangle,
  Wifi,
  WifiOff,
  ShieldOff,
  Sparkles,
  Search,
} from "lucide-react";
import type { LoadedModelInfo } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import {
  windowCloseOrHide,
  windowIsMaximized,
  windowMinimize,
  windowToggleMaximize,
} from "@/lib/tauri";

interface TitlebarProps {
  activeModel: LoadedModelInfo | null;
  unloading: boolean;
  onUnloadModel: () => void;
  onOpenCommandPalette: () => void;
  daemonOnline: boolean;
  minimizeToTray: boolean;
  offlineMode: boolean;
  onToggleOfflineMode: () => void;
}

export const Titlebar: React.FC<TitlebarProps> = ({
  activeModel,
  unloading,
  onUnloadModel,
  onOpenCommandPalette,
  daemonOnline,
  minimizeToTray,
  offlineMode,
  onToggleOfflineMode,
}) => {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    windowIsMaximized()
      .then(setMaximized)
      .catch(() => {});
    const onResize = () => {
      windowIsMaximized()
        .then(setMaximized)
        .catch(() => {});
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const handleToggleMaximize = async () => {
    const next = await windowToggleMaximize();
    setMaximized(next);
  };

  return (
    <header
      data-tauri-drag-region
      onDoubleClick={(e) => {
        const target = e.target as HTMLElement;
        if (target.closest("button")) return;
        void handleToggleMaximize();
      }}
      className="relative h-9 shrink-0 flex items-center justify-between pl-3 pr-0 select-none z-30 border-b border-white/15 overflow-hidden"
      style={{
        background:
          "linear-gradient(90deg, var(--titlebar-from) 0%, var(--titlebar-via) 50%, var(--titlebar-to) 100%)",
      }}
    >
      {/* Subtle luminous sheen across the LM Studio-style indigo titlebar */}
      <div
        aria-hidden
        className="pointer-events-none absolute inset-0"
        style={{
          background:
            "radial-gradient(60% 180% at 50% 0%, rgba(255,255,255,0.22) 0%, transparent 70%)",
        }}
      />

      {/* Left: Daemon status or quick command trigger */}
      <div className="relative z-10 flex items-center gap-2 min-w-0" data-tauri-drag-region>
        <button
          type="button"
          onClick={onOpenCommandPalette}
          title="Quick switcher & commands (Ctrl+K)"
          className="h-6 px-2.5 rounded-full bg-white/14 hover:bg-white/22 border border-white/20 text-[11.5px] text-white/95 flex items-center gap-1.5 transition-colors backdrop-blur-md"
        >
          <Search size={11} className="text-white/80" />
          <span className="hidden sm:inline">Quick Jump</span>
          <kbd className="font-mono text-[9.5px] text-white/75 px-1 rounded bg-black/20">
            Ctrl K
          </kbd>
        </button>

        <button
          type="button"
          onClick={onToggleOfflineMode}
          disabled={!daemonOnline}
          title={
            offlineMode
              ? "Offline Mode active (zero internet access). Click to turn internet access back on."
              : "Online (local-only unless you pull/search). Click to turn off all internet access."
          }
          className={`h-6 px-2.5 rounded-full border text-[11px] font-medium flex items-center gap-1.5 transition-colors backdrop-blur-md disabled:opacity-50 ${
            offlineMode
              ? "bg-emerald-500/25 hover:bg-emerald-500/35 border-emerald-300/45 text-emerald-100"
              : "bg-white/12 hover:bg-white/22 border-white/20 text-white/90"
          }`}
        >
          {offlineMode ? (
            <>
              <ShieldOff size={11} className="text-emerald-200" />
              <span className="hidden sm:inline">Offline · Zero Net</span>
            </>
          ) : (
            <>
              <Wifi size={11} className="text-white/80" />
              <span className="hidden sm:inline">Online</span>
            </>
          )}
        </button>

        {!daemonOnline && (
          <span
            className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10.5px] font-mono bg-amber-400/20 border border-amber-300/35 text-amber-100"
            title="Waiting for local Case daemon"
          >
            <WifiOff size={10} />
            Connecting…
          </span>
        )}
      </div>

      {/* Center: LM Studio-style centered brand mark & title */}
      <div
        className="pointer-events-none absolute left-1/2 -translate-x-1/2 flex items-center gap-1.5 text-white"
        data-tauri-drag-region
      >
        <span className="h-4.5 w-4.5 rounded-md bg-white/18 border border-white/30 flex items-center justify-center shadow-sm">
          <Sparkles size={11} className="text-white" />
        </span>
        <span className="text-[12.5px] font-semibold tracking-tight text-white drop-shadow-[0_1px_2px_rgba(0,0,0,0.25)]">
          Case Studio
        </span>
      </div>

      {/* Right: Loaded model pill + native Windows controls */}
      <div className="relative z-10 flex items-center h-full">
        {activeModel && (
          <div className="mr-2 hidden md:flex items-center gap-1.5 h-6 pl-2.5 pr-1 rounded-full bg-black/25 border border-white/20 text-[11px] font-mono text-white backdrop-blur-md">
            <span
              className="h-1.5 w-1.5 rounded-full bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.9)] shrink-0"
              title={`Running on ${activeModel.backend.toUpperCase()} · port ${activeModel.port}`}
            />
            <span
              className="max-w-[150px] truncate text-white/95"
              title={activeModel.model_id}
            >
              {activeModel.model_id}
            </span>
            <span className="text-white/45">·</span>
            <span className="text-white/75">
              {formatBytes(activeModel.estimated_ram_bytes)}
            </span>
            {activeModel.fallback_warning && (
              <span
                className="text-amber-300"
                title={activeModel.fallback_warning}
              >
                <AlertTriangle size={11} />
              </span>
            )}
            <button
              type="button"
              onClick={onUnloadModel}
              disabled={unloading}
              title="Unload model from memory"
              className="ml-0.5 h-4 px-1.5 rounded-full text-[10px] font-sans font-medium text-white/85 hover:text-white hover:bg-rose-500/70 transition-colors flex items-center gap-1"
            >
              <Power size={9.5} />
              {unloading ? "…" : "Eject"}
            </button>
          </div>
        )}

        {/* Native Windows caption buttons */}
        <div className="flex items-center h-full">
          <button
            type="button"
            onClick={() => void windowMinimize()}
            title="Minimize"
            className="h-full w-11 flex items-center justify-center text-white/85 hover:text-white hover:bg-white/15 transition-colors"
          >
            <Minus size={13} strokeWidth={1.75} />
          </button>
          <button
            type="button"
            onClick={() => void handleToggleMaximize()}
            title={maximized ? "Restore" : "Maximize"}
            className="h-full w-11 flex items-center justify-center text-white/85 hover:text-white hover:bg-white/15 transition-colors"
          >
            {maximized ? (
              <Copy size={11} strokeWidth={1.75} />
            ) : (
              <Square size={11} strokeWidth={1.75} />
            )}
          </button>
          <button
            type="button"
            onClick={() => void windowCloseOrHide()}
            title={minimizeToTray ? "Hide to system tray" : "Quit Case"}
            className="h-full w-11 flex items-center justify-center text-white/85 hover:bg-[#E81123] hover:text-white transition-colors"
          >
            <X size={14} strokeWidth={1.75} />
          </button>
        </div>
      </div>
    </header>
  );
};
