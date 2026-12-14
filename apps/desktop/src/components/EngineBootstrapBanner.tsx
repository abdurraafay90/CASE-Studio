import React from "react";
import { Cpu, Download, Loader2, AlertCircle, CheckCircle2 } from "lucide-react";
import type { EngineInstallProgress, EngineStatus } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { GlassButton } from "@/components/liquid-glass";

interface EngineBootstrapBannerProps {
  status: EngineStatus | null;
  installing: boolean;
  progress: EngineInstallProgress | null;
  error: string | null;
  onInstall: () => void;
}

export const EngineBootstrapBanner: React.FC<EngineBootstrapBannerProps> = ({
  status,
  installing,
  progress,
  error,
  onInstall,
}) => {
  if (!status || (status.installed && !installing && !error)) {
    return null;
  }

  const pct =
    progress?.percent != null
      ? Math.min(100, Math.max(0, Math.round(progress.percent)))
      : progress && progress.bytes_total > 0
      ? Math.min(
          100,
          Math.round((progress.bytes_downloaded / progress.bytes_total) * 100)
        )
      : null;

  return (
    <div className="shrink-0 px-4 py-2.5 studio-pane border-b border-[var(--border-hairline)]">
      <div className="max-w-[980px] mx-auto flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2.5 min-w-0">
          <div className="h-7 w-7 rounded-xl bg-[var(--accent-soft)] text-indigo-400 flex items-center justify-center shrink-0">
            {installing ? (
              <Loader2 size={15} className="animate-spin" />
            ) : error ? (
              <AlertCircle size={15} className="text-[var(--danger)]" />
            ) : status.installed ? (
              <CheckCircle2 size={15} className="text-[var(--success)]" />
            ) : (
              <Cpu size={15} />
            )}
          </div>
          <div className="min-w-0">
            <div className="text-[12.5px] font-medium text-[var(--text-primary)] flex items-center gap-2">
              <span>
                {installing
                  ? "Installing llama.cpp inference engine…"
                  : error
                  ? "Engine setup encountered an error"
                  : "First-run setup: inference engine required"}
              </span>
              <span className="px-1.5 py-0.5 rounded-md font-mono text-[10.5px] uppercase bg-[var(--bg-elevated)] border border-[var(--border-hairline)] text-[var(--text-muted)]">
                {status.recommended_backend}
              </span>
            </div>
            <div className="text-[11.5px] text-[var(--text-muted)] truncate">
              {error ? (
                <span className="text-[var(--danger)]">{error}</span>
              ) : installing && progress ? (
                <span>
                  {progress.message}
                  {progress.bytes_total > 0 && (
                    <span className="font-mono ml-2 text-[var(--text-secondary)]">
                      {formatBytes(progress.bytes_downloaded)} /{" "}
                      {formatBytes(progress.bytes_total)}
                      {pct !== null ? ` (${pct}%)` : ""}
                    </span>
                  )}
                </span>
              ) : (
                `Download the optimized prebuilt llama-server (${status.recommended_backend.toUpperCase()}) binary to run models locally.`
              )}
            </div>
          </div>
        </div>

        <div className="flex items-center gap-3 shrink-0">
          {installing && pct !== null && (
            <div className="w-36 h-1.5 rounded-full bg-[var(--bg-canvas)] overflow-hidden border border-[var(--border-hairline)]">
              <div
                className="h-full bg-indigo-500 transition-all duration-200"
                style={{ width: `${pct}%` }}
              />
            </div>
          )}

          {!installing && (
            <GlassButton
              size="sm"
              material="tinted"
              onClick={onInstall}
              icon={<Download size={13} />}
              iconPosition="start"
              className="bg-indigo-600 text-white"
            >
              {error ? "Retry Setup" : "Install Engine"}
            </GlassButton>
          )}
        </div>
      </div>
    </div>
  );
};
