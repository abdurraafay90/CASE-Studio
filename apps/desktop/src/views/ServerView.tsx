import React, { useState } from "react";
import {
  Terminal,
  Cpu,
  Copy,
  Check,
  Power,
  Globe,
  Wifi,
  WifiOff,
  PanelLeftOpen,
  Code2,
} from "lucide-react";
import {
  api,
  type AppConfigPatch,
  type HardwareProfile,
  type LoadedModelInfo,
  type SettingsResponse,
} from "@/lib/api";
import { formatBytes, formatContextLength } from "@/lib/format";
import {
  GlassButton,
  GlassCard,
  GlassTabs,
} from "@/components/liquid-glass";
import { toast } from "@/components/liquid-glass/glass-toast";

interface ServerViewProps {
  daemonOnline: boolean;
  activeModel: LoadedModelInfo | null;
  unloading: boolean;
  settings: SettingsResponse | null;
  hardware: HardwareProfile | null;
  sidebarOpen: boolean;
  onToggleSidebar: () => void;
  onUnloadModel: () => void;
  onUpdateSettings: (patch: AppConfigPatch) => Promise<SettingsResponse | null>;
}

export const ServerView: React.FC<ServerViewProps> = ({
  daemonOnline,
  activeModel,
  unloading,
  settings,
  hardware,
  sidebarOpen,
  onToggleSidebar,
  onUnloadModel,
  onUpdateSettings,
}) => {
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const cfg = settings?.config;
  const fallbackHost = !cfg || cfg.host === "0.0.0.0" ? "127.0.0.1" : cfg.host;
  let port = cfg?.port ?? 11435;
  let ollamaUrl = `http://${fallbackHost}:${port}`;
  try {
    const parsed = new URL(api.getBaseUrl());
    const parsedHost =
      parsed.hostname === "0.0.0.0" ? "127.0.0.1" : parsed.hostname;
    const parsedPort = parsed.port
      ? Number(parsed.port)
      : parsed.protocol === "https:"
        ? 443
        : 80;
    if (parsedHost && Number.isFinite(parsedPort)) {
      port = parsedPort;
      ollamaUrl = `${parsed.protocol}//${parsedHost}${parsed.port ? `:${parsed.port}` : ""}`;
    }
  } catch {
    // Fall back to settings?.config when api.getBaseUrl() is invalid.
  }
  const openAiUrl = `${ollamaUrl}/v1`;

  const curlSnippet = `curl ${openAiUrl}/chat/completions \\
  -H "Content-Type: application/json" \\
  -d '{
    "model": "${activeModel?.model_id || "your-model-id"}",
    "messages": [{ "role": "user", "content": "Hello from Case Studio!" }],
    "stream": true
  }'`;

  const copyText = async (key: string, label: string, value: string) => {
    try {
      await navigator.clipboard.writeText(value);
      setCopiedKey(key);
      toast.success(`${label} copied`);
      setTimeout(() => setCopiedKey(null), 1500);
    } catch {
      // ignore
    }
  };

  return (
    <div className="relative isolate flex-1 flex flex-col min-h-0 bg-[var(--bg-canvas)] overflow-hidden">
      {/* Ambient backdrop orbs for WebGL2 glass refraction */}
      <div aria-hidden className="pointer-events-none absolute inset-0 -z-10 overflow-hidden">
        <span
          className="absolute -top-24 right-1/4 h-72 w-96 rounded-full opacity-25 dark:opacity-20"
          style={{
            background:
              "radial-gradient(circle, rgba(91, 108, 249, 0.55) 0%, transparent 72%)",
          }}
        />
        <span
          className="absolute bottom-8 left-1/4 h-64 w-80 rounded-full opacity-18 dark:opacity-15"
          style={{
            background:
              "radial-gradient(circle, rgba(16, 185, 129, 0.45) 0%, transparent 72%)",
          }}
        />
      </div>

      {/* Header */}
      <div className="h-12 shrink-0 px-5 border-b border-[var(--border-hairline)] flex items-center justify-between gap-3 bg-[var(--bg-canvas)]/55 backdrop-blur-md">
        <div className="flex items-center gap-2.5">
          {!sidebarOpen && (
            <GlassButton
              size="sm"
              material="clear"
              tint={0.35}
              aria-label="Open sidebar"
              onClick={onToggleSidebar}
              className="w-8 !px-0"
            >
              <PanelLeftOpen size={14} />
            </GlassButton>
          )}
          <Terminal size={15} className="text-indigo-400" />
          <h1 className="text-[14px] font-semibold text-[var(--text-primary)]">
            Local Model Server
          </h1>
        </div>

        <span
          className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[11px] font-mono border ${
            daemonOnline
              ? "bg-[var(--success-soft)] text-[var(--success)] border-[var(--success)]/30"
              : "bg-[var(--warning-soft)] text-[var(--warning)] border-[var(--warning)]/30"
          }`}
        >
          {daemonOnline ? <Wifi size={11} /> : <WifiOff size={11} />}
          {daemonOnline ? `Listening on :${port}` : "Connecting…"}
        </span>
      </div>

      {/* Scrollable Body */}
      <div className="flex-1 overflow-y-auto px-6 py-6">
        <div className="max-w-[900px] mx-auto space-y-6 pb-8">
          {/* Refractive Hero Cards over cleanly clipped luminous auras */}
          <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
            {/* Active Loaded Model GlassCard */}
            <div className="relative isolate rounded-[22px] overflow-hidden">
              <div
                aria-hidden
                className="pointer-events-none absolute inset-0 -z-10"
                style={{
                  background:
                    "radial-gradient(circle at 10% 10%, rgba(99, 102, 241, 0.55), transparent 55%), radial-gradient(circle at 90% 90%, rgba(34, 211, 238, 0.45), transparent 55%)",
                }}
              />
              <GlassCard tint={0.68} className="rounded-[22px] p-5 h-full flex flex-col justify-between gap-4">
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11px] font-semibold uppercase tracking-wider opacity-70">
                      Loaded Runtime Model
                    </span>
                    <span
                      className={`px-2 py-0.5 rounded-full text-[10.5px] font-mono ${
                        activeModel
                          ? "bg-emerald-500/20 text-emerald-300"
                          : "bg-white/10 opacity-70"
                      }`}
                    >
                      {activeModel ? activeModel.backend.toUpperCase() : "Standby"}
                    </span>
                  </div>
                  <div className="text-[16px] font-semibold tracking-tight truncate">
                    {activeModel ? activeModel.model_id : "No model loaded in memory"}
                  </div>
                  <div className="text-[12px] font-mono opacity-75">
                    {activeModel
                      ? `${formatBytes(activeModel.estimated_ram_bytes)} RAM · ${formatContextLength(
                          activeModel.ctx_size
                        )} ctx · port ${activeModel.port}`
                      : "Send a chat or API request to load a model on demand."}
                  </div>
                </div>

                {activeModel && (
                  <div className="flex justify-end">
                    <GlassButton
                      size="sm"
                      material="tinted"
                      disabled={unloading}
                      onClick={onUnloadModel}
                      icon={<Power size={13} />}
                      iconPosition="start"
                      className="bg-rose-600 text-white"
                    >
                      {unloading ? "Unloading…" : "Eject Model"}
                    </GlassButton>
                  </div>
                )}
              </GlassCard>
            </div>

            {/* Hardware Acceleration Card */}
            <div className="relative isolate rounded-[22px] overflow-hidden">
              <div
                aria-hidden
                className="pointer-events-none absolute inset-0 -z-10"
                style={{
                  background:
                    "radial-gradient(circle at 88% 15%, rgba(139, 92, 246, 0.52), transparent 55%), radial-gradient(circle at 12% 88%, rgba(59, 130, 246, 0.45), transparent 55%)",
                }}
              />
              <GlassCard tint={0.68} className="rounded-[22px] p-5 h-full flex flex-col justify-between gap-3">
                <div className="flex items-center justify-between">
                  <span className="inline-flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider opacity-70">
                    <Cpu size={12} />
                    Local Hardware
                  </span>
                  {hardware && (
                    <span className="px-2 py-0.5 rounded-full text-[10.5px] font-mono uppercase bg-indigo-500/20 text-indigo-200">
                      {hardware.recommended_backend}
                    </span>
                  )}
                </div>

                {hardware ? (
                  <div className="space-y-1.5">
                    <div className="text-[14px] font-semibold truncate">
                      {hardware.gpus[0]?.name || hardware.cpu_brand}
                    </div>
                    <div className="text-[12px] font-mono opacity-80">
                      {formatBytes(hardware.total_ram_bytes)} RAM (
                      {formatBytes(hardware.available_ram_bytes)} free) ·{" "}
                      {hardware.cpu_physical_cores}C / {hardware.cpu_logical_cores}T
                    </div>
                  </div>
                ) : (
                  <div className="text-[12.5px] opacity-75">
                    Probing system compute profile…
                  </div>
                )}
              </GlassCard>
            </div>
          </div>

          {/* OpenAI + Ollama Compatible Endpoints */}
          <section className="rounded-2xl studio-card overflow-hidden">
            <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] flex flex-wrap items-center justify-between gap-3">
              <div className="flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
                <Globe size={14} className="text-indigo-400" />
                Compatible Local Endpoints
              </div>

              {cfg && (
                <GlassTabs
                  aria-label="Local server port"
                  size="sm"
                  value={cfg.port === 11434 ? "11434" : "11435"}
                  onValueChange={(val) => {
                    const nextPort = Number(val);
                    void onUpdateSettings({ port: nextPort }).then(() => {
                      toast.info(`Server port set to ${nextPort}`, {
                        description: "Restart Case to bind the new port.",
                      });
                    });
                  }}
                  options={[
                    { value: "11435", label: ":11435 (Case)" },
                    { value: "11434", label: ":11434 (Ollama)" },
                  ]}
                />
              )}
            </div>

            <div className="p-5 grid grid-cols-1 sm:grid-cols-2 gap-3.5">
              {[
                { key: "openai", label: "OpenAI-Compatible Base URL", url: openAiUrl },
                { key: "ollama", label: "Ollama-Compatible Base URL", url: ollamaUrl },
              ].map((item) => (
                <div
                  key={item.key}
                  className="p-3.5 rounded-xl bg-[var(--bg-canvas)]/75 border border-[var(--border-hairline)] flex items-center justify-between gap-3"
                >
                  <div className="min-w-0">
                    <div className="text-[11px] text-[var(--text-muted)]">
                      {item.label}
                    </div>
                    <code className="block mt-1 font-mono text-[12.5px] text-[var(--text-primary)] truncate selectable">
                      {item.url}
                    </code>
                  </div>
                  <GlassButton
                    size="sm"
                    material="clear"
                    tint={0.35}
                    aria-label={`Copy ${item.label}`}
                    onClick={() => void copyText(item.key, item.label, item.url)}
                    className="w-8 !px-0 shrink-0"
                  >
                    {copiedKey === item.key ? (
                      <Check size={13} className="text-emerald-400" />
                    ) : (
                      <Copy size={13} />
                    )}
                  </GlassButton>
                </div>
              ))}
            </div>
          </section>

          {/* Quick cURL Example */}
          <section className="rounded-2xl studio-card overflow-hidden">
            <div className="px-5 py-3 border-b border-[var(--border-hairline)] flex items-center justify-between">
              <div className="flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
                <Code2 size={14} className="text-indigo-400" />
                Quick API Request
              </div>
              <GlassButton
                size="sm"
                material="clear"
                tint={0.35}
                onClick={() => void copyText("curl", "cURL command", curlSnippet)}
                icon={
                  copiedKey === "curl" ? (
                    <Check size={12} className="text-emerald-400" />
                  ) : (
                    <Copy size={12} />
                  )
                }
                iconPosition="start"
              >
                {copiedKey === "curl" ? "Copied" : "Copy cURL"}
              </GlassButton>
            </div>
            <pre className="p-4 overflow-x-auto text-[12px] font-mono leading-relaxed text-[var(--text-secondary)] bg-[var(--code-bg)] m-0 selectable">
              {curlSnippet}
            </pre>
          </section>
        </div>
      </div>
    </div>
  );
};
