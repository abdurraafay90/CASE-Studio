import React from "react";
import { ShieldOff, WifiOff, Settings, Wifi, X, PauseCircle } from "lucide-react";
import { GlassButton } from "@/components/liquid-glass";

interface OfflineBlockedModalProps {
  open: boolean;
  mode: "blocked" | "paused_midway";
  actionLabel?: string;
  pausedCount?: number;
  onClose: () => void;
  onOpenOfflineSettings: () => void;
  onTurnOnInternet?: () => void;
}

export const OfflineBlockedModal: React.FC<OfflineBlockedModalProps> = ({
  open,
  mode,
  actionLabel,
  pausedCount = 0,
  onClose,
  onOpenOfflineSettings,
  onTurnOnInternet,
}) => {
  if (!open) return null;

  const isPausedMidway = mode === "paused_midway";

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 backdrop-blur-sm p-4"
      onClick={onClose}
      role="dialog"
      aria-modal="true"
      aria-labelledby="offline-modal-title"
    >
      <div
        className="w-full max-w-[460px] rounded-2xl studio-card shadow-[var(--shadow-floating)] overflow-hidden border border-[var(--border-strong)]"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="px-5 py-4 border-b border-[var(--border-hairline)] flex items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="h-8 w-8 rounded-xl bg-emerald-500/15 text-emerald-400 flex items-center justify-center shrink-0">
              {isPausedMidway ? <PauseCircle size={16} /> : <WifiOff size={16} />}
            </div>
            <div>
              <h2
                id="offline-modal-title"
                className="text-[14px] font-semibold text-[var(--text-primary)]"
              >
                {isPausedMidway
                  ? "Internet Access Turned Off — Transfers Paused"
                  : "Internet Access Is Turned Off"}
              </h2>
              <div className="text-[11px] font-mono text-emerald-400/90 flex items-center gap-1">
                <ShieldOff size={10} />
                Zero-Network Offline Mode Active
              </div>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close modal"
            className="h-7 w-7 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] flex items-center justify-center"
          >
            <X size={14} />
          </button>
        </div>

        <div className="p-5 space-y-3 text-[12.5px] text-[var(--text-secondary)] leading-relaxed">
          {isPausedMidway ? (
            <>
              <p>
                Offline Mode was turned on, so all outbound internet connections were blocked immediately.
                {pausedCount > 0
                  ? ` ${pausedCount} active transfer${pausedCount === 1 ? " was" : "s were"} safely paused with partial progress preserved on disk.`
                  : " Active transfers were stopped safely."}
              </p>
              <p className="text-[var(--text-muted)]">
                Turn internet access back on from <strong>Settings &rarr; Privacy &amp; Offline Mode</strong> (or the Titlebar toggle) whenever you want to resume downloading. Local chat and installed models remain fully available offline.
              </p>
            </>
          ) : (
            <>
              <p>
                Case could not {actionLabel || "connect to the internet"} because{" "}
                <strong className="text-[var(--text-primary)]">Offline Mode (Zero Internet Access)</strong>{" "}
                is enabled.
              </p>
              <p className="text-[var(--text-muted)]">
                While Offline Mode is on, Hugging Face searches, model downloads, engine updates, and remote URLs are completely blocked. Turn it off in{" "}
                <button
                  type="button"
                  onClick={onOpenOfflineSettings}
                  className="text-indigo-400 hover:text-indigo-300 underline underline-offset-2 font-medium"
                >
                  Settings &rarr; Offline Mode
                </button>{" "}
                to allow this download.
              </p>
            </>
          )}
        </div>

        <div className="px-5 py-3.5 border-t border-[var(--border-hairline)] bg-[var(--bg-canvas)]/45 flex flex-wrap items-center justify-end gap-2">
          <GlassButton size="sm" material="clear" tint={0.35} onClick={onClose}>
            {isPausedMidway ? "Got It" : "Keep Offline"}
          </GlassButton>
          {!isPausedMidway && onTurnOnInternet && (
            <GlassButton
              size="sm"
              material="clear"
              tint={0.45}
              onClick={onTurnOnInternet}
              icon={<Wifi size={12} />}
              iconPosition="start"
            >
              Turn On Internet Access
            </GlassButton>
          )}
          <GlassButton
            size="sm"
            material="tinted"
            onClick={onOpenOfflineSettings}
            icon={<Settings size={12} />}
            iconPosition="start"
            className="bg-indigo-600 text-white"
          >
            Open Offline Settings
          </GlassButton>
        </div>
      </div>
    </div>
  );
};
