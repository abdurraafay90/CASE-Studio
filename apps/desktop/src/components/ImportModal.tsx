import React, { useEffect, useState } from "react";
import { X, FolderInput, FileCode2, Eye, HardDrive } from "lucide-react";
import { isTauriEnv, pickGgufFile } from "@/lib/tauri";
import { GlassButton } from "@/components/liquid-glass";

interface ImportModalProps {
  open: boolean;
  onClose: () => void;
  onImport: (payload: {
    file_path: string;
    name?: string;
    mmproj_path?: string;
    copy: boolean;
  }) => Promise<void>;
}

export const ImportModal: React.FC<ImportModalProps> = ({
  open,
  onClose,
  onImport,
}) => {
  const [filePath, setFilePath] = useState("");
  const [mmprojPath, setMmprojPath] = useState("");
  const [name, setName] = useState("");
  const [copyMode, setCopyMode] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setFilePath("");
    setMmprojPath("");
    setName("");
    setCopyMode(false);
    setError(null);
  }, [open]);

  if (!open) return null;

  const handleBrowseMain = async () => {
    const picked = await pickGgufFile("Select Primary .gguf Model File");
    if (picked) setFilePath(picked);
  };

  const handleBrowseMmproj = async () => {
    const picked = await pickGgufFile("Select Vision Projector (mmproj.gguf)");
    if (picked) setMmprojPath(picked);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!filePath.trim()) {
      setError("Choose or enter the path to a local .gguf file.");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      await onImport({
        file_path: filePath.trim(),
        name: name.trim() || undefined,
        mmproj_path: mmprojPath.trim() || undefined,
        copy: copyMode,
      });
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 backdrop-blur-sm p-4"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <form
        onSubmit={(e) => void handleSubmit(e)}
        className="w-full max-w-[520px] rounded-2xl studio-card border border-[var(--border-strong)] overflow-hidden"
        style={{ boxShadow: "var(--shadow-floating)" }}
      >
        <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] flex items-center justify-between">
          <div className="flex items-center gap-2">
            <FolderInput size={15} className="text-indigo-400" />
            <h2 className="text-[14px] font-semibold text-[var(--text-primary)]">
              Import Local .gguf Model
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="p-1 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
          >
            <X size={15} />
          </button>
        </div>

        <div className="p-5 space-y-4">
          <div className="space-y-1.5">
            <label className="text-[12px] font-medium text-[var(--text-secondary)] flex items-center gap-1.5">
              <FileCode2 size={13} className="text-[var(--text-muted)]" />
              Primary GGUF File
            </label>
            <div className="flex items-center gap-2">
              <input
                value={filePath}
                onChange={(e) => setFilePath(e.target.value)}
                placeholder="D:\Models\qwen2.5-7b-q4_k_m.gguf"
                className="flex-1 h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none focus:border-[var(--accent)]"
              />
              {isTauriEnv() && (
                <GlassButton
                  size="sm"
                  material="clear"
                  tint={0.35}
                  onClick={() => void handleBrowseMain()}
                >
                  Browse…
                </GlassButton>
              )}
            </div>
          </div>

          <div className="space-y-1.5">
            <label className="text-[12px] font-medium text-[var(--text-secondary)] flex items-center gap-1.5">
              <Eye size={13} className="text-[var(--text-muted)]" />
              Vision Projector (mmproj.gguf)
              <span className="text-[11px] font-normal text-[var(--text-faint)]">
                Optional
              </span>
            </label>
            <div className="flex items-center gap-2">
              <input
                value={mmprojPath}
                onChange={(e) => setMmprojPath(e.target.value)}
                placeholder="Optional companion mmproj file for multimodal vision"
                className="flex-1 h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none focus:border-[var(--accent)]"
              />
              {isTauriEnv() && (
                <GlassButton
                  size="sm"
                  material="clear"
                  tint={0.35}
                  onClick={() => void handleBrowseMmproj()}
                >
                  Browse…
                </GlassButton>
              )}
            </div>
          </div>

          <div className="space-y-1.5">
            <label className="block text-[12px] font-medium text-[var(--text-secondary)]">
              Model ID / Alias{" "}
              <span className="text-[11px] font-normal text-[var(--text-faint)]">
                (auto-detected from GGUF header if blank)
              </span>
            </label>
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="e.g. my-local-model:q4_k_m"
              className="w-full h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none focus:border-[var(--accent)]"
            />
          </div>

          <div className="space-y-1.5">
            <label className="text-[12px] font-medium text-[var(--text-secondary)] flex items-center gap-1.5">
              <HardDrive size={13} className="text-[var(--text-muted)]" />
              Storage Strategy
            </label>
            <div className="grid grid-cols-2 gap-2.5">
              <button
                type="button"
                onClick={() => setCopyMode(false)}
                className={`p-3 rounded-xl border text-left transition-colors ${
                  !copyMode
                    ? "bg-[var(--accent-soft)] border-[var(--accent)] text-[var(--text-primary)]"
                    : "bg-[var(--bg-canvas)]/70 border-[var(--border-hairline)] text-[var(--text-muted)] hover:border-[var(--border-strong)]"
                }`}
              >
                <div className="text-[12.5px] font-medium">Reference in place</div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                  Instant · 0 extra disk space
                </div>
              </button>
              <button
                type="button"
                onClick={() => setCopyMode(true)}
                className={`p-3 rounded-xl border text-left transition-colors ${
                  copyMode
                    ? "bg-[var(--accent-soft)] border-[var(--accent)] text-[var(--text-primary)]"
                    : "bg-[var(--bg-canvas)]/70 border-[var(--border-hairline)] text-[var(--text-muted)] hover:border-[var(--border-strong)]"
                }`}
              >
                <div className="text-[12.5px] font-medium">Copy to Case folder</div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                  Managed inside models directory
                </div>
              </button>
            </div>
          </div>

          {error && (
            <div className="px-3 py-2 rounded-xl bg-[var(--danger-soft)] text-[var(--danger)] text-[12px]">
              {error}
            </div>
          )}
        </div>

        <div className="px-5 py-3.5 border-t border-[var(--border-hairline)] flex items-center justify-end gap-2.5">
          <GlassButton size="sm" material="clear" tint={0.35} onClick={onClose}>
            Cancel
          </GlassButton>
          <GlassButton
            type="submit"
            size="sm"
            material="tinted"
            disabled={submitting}
            className="bg-indigo-600 text-white"
          >
            {submitting ? "Inspecting GGUF…" : "Import Model"}
          </GlassButton>
        </div>
      </form>
    </div>
  );
};
