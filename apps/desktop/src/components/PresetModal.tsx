import React, { useEffect, useState } from "react";
import { X, Sparkles, Code2, Sliders } from "lucide-react";
import type { ModelParameters, ModelRecord, PresetRecord } from "@/lib/api";
import { GlassButton, GlassTabs } from "@/components/liquid-glass";

interface PresetModalProps {
  open: boolean;
  models: ModelRecord[];
  editingPreset?: PresetRecord | null;
  initialBaseModelId?: string;
  initialParams?: ModelParameters;
  initialSystemPrompt?: string;
  onClose: () => void;
  onSave: (payload: {
    id: string;
    isEdit: boolean;
    base_model_id?: string;
    system_prompt?: string;
    parameters?: ModelParameters;
    modelfile?: string;
  }) => Promise<void>;
}

function buildModelfile(
  baseModelId: string,
  systemPrompt: string,
  temperature: string,
  numCtx: string,
  topP: string,
  repeatPenalty: string,
  stops: string
): string {
  const lines: string[] = [`FROM ${baseModelId || "<base-model-id>"}`];
  if (systemPrompt.trim()) {
    lines.push(`SYSTEM """\n${systemPrompt.trim()}\n"""`);
  }
  if (temperature.trim()) lines.push(`PARAMETER temperature ${temperature.trim()}`);
  if (numCtx.trim()) lines.push(`PARAMETER num_ctx ${numCtx.trim()}`);
  if (topP.trim()) lines.push(`PARAMETER top_p ${topP.trim()}`);
  if (repeatPenalty.trim())
    lines.push(`PARAMETER repeat_penalty ${repeatPenalty.trim()}`);
  for (const s of stops
    .split(",")
    .map((x) => x.trim())
    .filter(Boolean)) {
    lines.push(`PARAMETER stop "${s}"`);
  }
  return lines.join("\n");
}

export const PresetModal: React.FC<PresetModalProps> = ({
  open,
  models,
  editingPreset,
  initialBaseModelId,
  initialParams,
  initialSystemPrompt,
  onClose,
  onSave,
}) => {
  const [tab, setTab] = useState<"visual" | "raw">("visual");
  const [name, setName] = useState("");
  const [baseModelId, setBaseModelId] = useState("");
  const [systemPrompt, setSystemPrompt] = useState("");
  const [temperature, setTemperature] = useState("0.7");
  const [numCtx, setNumCtx] = useState("4096");
  const [topP, setTopP] = useState("");
  const [repeatPenalty, setRepeatPenalty] = useState("");
  const [stops, setStops] = useState("");
  const [rawModelfile, setRawModelfile] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setTab("visual");
    if (editingPreset) {
      setName(editingPreset.id);
      setBaseModelId(editingPreset.base_model_id);
      setSystemPrompt(editingPreset.system_prompt || "");
      setTemperature(
        editingPreset.parameters.temperature != null
          ? String(editingPreset.parameters.temperature)
          : ""
      );
      setNumCtx(
        editingPreset.parameters.num_ctx != null
          ? String(editingPreset.parameters.num_ctx)
          : ""
      );
      setTopP(
        editingPreset.parameters.top_p != null
          ? String(editingPreset.parameters.top_p)
          : ""
      );
      setRepeatPenalty(
        editingPreset.parameters.repeat_penalty != null
          ? String(editingPreset.parameters.repeat_penalty)
          : ""
      );
      setStops((editingPreset.parameters.stop || []).join(", "));
      setRawModelfile(
        editingPreset.modelfile_raw ||
          buildModelfile(
            editingPreset.base_model_id,
            editingPreset.system_prompt || "",
            editingPreset.parameters.temperature != null
              ? String(editingPreset.parameters.temperature)
              : "",
            editingPreset.parameters.num_ctx != null
              ? String(editingPreset.parameters.num_ctx)
              : "",
            editingPreset.parameters.top_p != null
              ? String(editingPreset.parameters.top_p)
              : "",
            editingPreset.parameters.repeat_penalty != null
              ? String(editingPreset.parameters.repeat_penalty)
              : "",
            (editingPreset.parameters.stop || []).join(", ")
          )
      );
    } else {
      const defaultBase = initialBaseModelId || models[0]?.id || "";
      const initTemp =
        initialParams?.temperature != null
          ? String(initialParams.temperature)
          : "0.7";
      const initCtx =
        initialParams?.num_ctx != null ? String(initialParams.num_ctx) : "4096";
      const initTopP =
        initialParams?.top_p != null ? String(initialParams.top_p) : "";
      const initRep =
        initialParams?.repeat_penalty != null
          ? String(initialParams.repeat_penalty)
          : "";
      const initSys = initialSystemPrompt || "";
      setName("");
      setBaseModelId(defaultBase);
      setSystemPrompt(initSys);
      setTemperature(initTemp);
      setNumCtx(initCtx);
      setTopP(initTopP);
      setRepeatPenalty(initRep);
      setStops("");
      setRawModelfile(
        buildModelfile(defaultBase, initSys, initTemp, initCtx, initTopP, initRep, "")
      );
    }
  }, [open, editingPreset, initialBaseModelId, initialParams, initialSystemPrompt, models]);

  if (!open) return null;

  const handleTabChange = (next: string) => {
    if (next === "raw") {
      setRawModelfile(
        buildModelfile(
          baseModelId,
          systemPrompt,
          temperature,
          numCtx,
          topP,
          repeatPenalty,
          stops
        )
      );
      setTab("raw");
    } else {
      setTab("visual");
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmedName = name.trim();
    if (!trimmedName) {
      setError("Enter a preset name (e.g. my-coder:latest).");
      return;
    }
    setSaving(true);
    setError(null);
    try {
      if (tab === "raw") {
        await onSave({
          id: trimmedName,
          isEdit: Boolean(editingPreset),
          modelfile: rawModelfile,
        });
      } else {
        if (!baseModelId) {
          setError("Select an installed base model.");
          setSaving(false);
          return;
        }
        const parameters: ModelParameters = {};
        if (temperature.trim()) parameters.temperature = Number(temperature);
        if (numCtx.trim()) parameters.num_ctx = Number(numCtx);
        if (topP.trim()) parameters.top_p = Number(topP);
        if (repeatPenalty.trim())
          parameters.repeat_penalty = Number(repeatPenalty);
        const stopArr = stops
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean);
        if (stopArr.length) parameters.stop = stopArr;

        await onSave({
          id: trimmedName,
          isEdit: Boolean(editingPreset),
          base_model_id: baseModelId,
          system_prompt: editingPreset
            ? systemPrompt.trim()
            : systemPrompt.trim() || undefined,
          parameters,
        });
      }
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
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
        className="w-full max-w-[560px] rounded-2xl studio-card border border-[var(--border-strong)] overflow-hidden"
        style={{ boxShadow: "var(--shadow-floating)" }}
      >
        <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Sparkles size={15} className="text-indigo-400" />
            <h2 className="text-[14px] font-semibold text-[var(--text-primary)]">
              {editingPreset
                ? `Edit Preset: ${editingPreset.id}`
                : "Save Model Preset"}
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

        <div className="px-5 pt-3.5 flex items-center justify-between gap-3">
          <GlassTabs
            aria-label="Preset editor mode"
            size="sm"
            value={tab}
            onValueChange={handleTabChange}
            options={[
              { value: "visual", label: "Visual", icon: <Sliders size={12} /> },
              { value: "raw", label: "Modelfile", icon: <Code2 size={12} /> },
            ]}
          />
          <span className="text-[11px] text-[var(--text-faint)]">
            Zero disk duplication
          </span>
        </div>

        <div className="p-5 space-y-3.5 max-h-[65vh] overflow-y-auto">
          <div className="space-y-1">
            <label className="block text-[12px] font-medium text-[var(--text-secondary)]">
              Preset Name
            </label>
            <input
              value={name}
              disabled={Boolean(editingPreset)}
              onChange={(e) => setName(e.target.value)}
              placeholder="e.g. rust-reviewer:latest"
              className="w-full h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[13px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none focus:border-[var(--accent)] disabled:opacity-60"
            />
          </div>

          {tab === "visual" ? (
            <>
              <div className="space-y-1">
                <label className="block text-[12px] font-medium text-[var(--text-secondary)]">
                  Base Model
                </label>
                <select
                  value={baseModelId}
                  onChange={(e) => setBaseModelId(e.target.value)}
                  className="w-full h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] font-mono text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                >
                  {models.length === 0 && (
                    <option value="">No installed models available</option>
                  )}
                  {models.map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.id} ({m.quantization || "GGUF"})
                    </option>
                  ))}
                </select>
              </div>

              <div className="space-y-1">
                <label className="block text-[12px] font-medium text-[var(--text-secondary)]">
                  System Prompt
                </label>
                <textarea
                  rows={4}
                  value={systemPrompt}
                  onChange={(e) => setSystemPrompt(e.target.value)}
                  placeholder="You are a concise, senior systems engineer..."
                  className="w-full p-2.5 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none focus:border-[var(--accent)] resize-none"
                />
              </div>

              <div className="grid grid-cols-2 gap-3">
                <div className="space-y-1">
                  <label className="block text-[11.5px] text-[var(--text-muted)]">
                    Temperature
                  </label>
                  <input
                    type="number"
                    step="0.05"
                    min="0"
                    max="2"
                    value={temperature}
                    onChange={(e) => setTemperature(e.target.value)}
                    className="w-full h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] font-mono text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                  />
                </div>
                <div className="space-y-1">
                  <label className="block text-[11.5px] text-[var(--text-muted)]">
                    Context Size (num_ctx)
                  </label>
                  <input
                    type="number"
                    step="1024"
                    min="512"
                    value={numCtx}
                    onChange={(e) => setNumCtx(e.target.value)}
                    className="w-full h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] font-mono text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                  />
                </div>
                <div className="space-y-1">
                  <label className="block text-[11.5px] text-[var(--text-muted)]">
                    Top P
                  </label>
                  <input
                    type="number"
                    step="0.05"
                    min="0"
                    max="1"
                    value={topP}
                    placeholder="default"
                    onChange={(e) => setTopP(e.target.value)}
                    className="w-full h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none focus:border-[var(--accent)]"
                  />
                </div>
                <div className="space-y-1">
                  <label className="block text-[11.5px] text-[var(--text-muted)]">
                    Repeat Penalty
                  </label>
                  <input
                    type="number"
                    step="0.05"
                    min="0.5"
                    max="2"
                    value={repeatPenalty}
                    placeholder="default"
                    onChange={(e) => setRepeatPenalty(e.target.value)}
                    className="w-full h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none focus:border-[var(--accent)]"
                  />
                </div>
              </div>

              <div className="space-y-1">
                <label className="block text-[11.5px] text-[var(--text-muted)]">
                  Stop Sequences (comma separated)
                </label>
                <input
                  value={stops}
                  onChange={(e) => setStops(e.target.value)}
                  placeholder="e.g. <|im_end|>, </s>"
                  className="w-full h-8 px-3 rounded-xl bg-[var(--bg-canvas)]/80 border border-[var(--border-hairline)] text-[12.5px] font-mono text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none focus:border-[var(--accent)]"
                />
              </div>
            </>
          ) : (
            <div className="space-y-1">
              <label className="block text-[12px] font-medium text-[var(--text-secondary)]">
                Ollama-Compatible Modelfile
              </label>
              <textarea
                rows={11}
                value={rawModelfile}
                onChange={(e) => setRawModelfile(e.target.value)}
                spellCheck={false}
                className="w-full p-3 rounded-xl bg-[var(--code-bg)] border border-[var(--border-hairline)] text-[12px] font-mono leading-relaxed text-[var(--text-primary)] outline-none focus:border-[var(--accent)] resize-none"
              />
            </div>
          )}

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
            disabled={saving}
            className="bg-indigo-600 text-white"
          >
            {saving
              ? "Saving…"
              : editingPreset
              ? "Update Preset"
              : "Create Preset"}
          </GlassButton>
        </div>
      </form>
    </div>
  );
};
