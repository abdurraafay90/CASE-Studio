import React from "react";
import {
  ArrowLeft,
  ArrowUpRight,
  Download,
  Heart,
  Scale,
  Cpu,
  Pause,
  Play,
  X,
  Check,
  Lock,
  Layers,
  Eye,
  MessageSquare,
  Loader2,
  FileText,
  Search,
  Sparkles,
} from "lucide-react";
import type {
  DownloadRecord,
  HfModelCard,
  HfQuantOption,
  ModelRecord,
} from "@/lib/api";
import {
  formatBytes,
  formatCompactNumber,
  formatEta,
  formatSpeed,
} from "@/lib/format";
import { CapabilityPill, FitBadge } from "./CapabilityPills";
import { ModelCardMarkdown } from "./ModelCardMarkdown";
import { GlassButton } from "@/components/liquid-glass";

interface ModelCardPanelProps {
  card: HfModelCard | null;
  localModel?: ModelRecord | null;
  loading: boolean;
  error: string | null;
  installedModels: ModelRecord[];
  downloads: DownloadRecord[];
  onBack: () => void;
  onSelectRepo?: (repoId: string) => void;
  onSearchHub?: (query: string) => void;
  onPullQuant: (card: HfModelCard, quant: HfQuantOption) => void;
  onPauseDownload: (id: string) => void;
  onResumeDownload: (id: string) => void;
  onCancelDownload: (id: string) => void;
  onChatWithModel: (modelId: string) => void;
  offlineMode?: boolean;
}

export const ModelCardPanel: React.FC<ModelCardPanelProps> = ({
  card,
  localModel,
  loading,
  error,
  installedModels,
  downloads,
  onBack,
  onSelectRepo,
  onSearchHub,
  onPullQuant,
  onPauseDownload,
  onResumeDownload,
  onCancelDownload,
  onChatWithModel,
  offlineMode = false,
}) => {
  if (loading) {
    return (
      <div className="flex-1 flex flex-col items-center justify-center gap-3 text-[var(--text-muted)]">
        <Loader2 size={20} className="animate-spin text-indigo-400" />
        <span className="text-[13px]">
          Fetching model card & quantization matrix…
        </span>
      </div>
    );
  }

  if (error) {
    return (
      <div className="flex-1 overflow-y-auto p-6">
        <div className="max-w-[920px] mx-auto space-y-4">
          <GlassButton
            size="sm"
            material="clear"
            tint={0.35}
            onClick={onBack}
            icon={<ArrowLeft size={14} />}
            iconPosition="start"
          >
            Back to Models
          </GlassButton>
          <div className="p-4 rounded-2xl bg-[var(--danger-soft)] border border-[var(--danger)]/30 text-[var(--danger)] text-[13px] selectable">
            Failed to load model card: {error}
          </div>
        </div>
      </div>
    );
  }

  if (!card && localModel) {
    return (
      <div className="flex-1 overflow-y-auto p-6">
        <div className="max-w-[920px] mx-auto space-y-6">
          <div className="flex items-center justify-between gap-3">
            <GlassButton
              size="sm"
              material="clear"
              tint={0.35}
              onClick={onBack}
              icon={<ArrowLeft size={14} />}
              iconPosition="start"
            >
              Back to Models
            </GlassButton>
            <GlassButton
              size="sm"
              material="tinted"
              onClick={() => onChatWithModel(localModel.id)}
              icon={<MessageSquare size={13} />}
              iconPosition="start"
              className="bg-indigo-600 text-white"
            >
              Open in Chat
            </GlassButton>
          </div>

          <div className="p-5 rounded-2xl studio-card space-y-3">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div>
                <h1 className="text-[18px] font-semibold text-[var(--text-primary)]">
                  {localModel.display_name || localModel.id}
                </h1>
                <div className="mt-0.5 font-mono text-[12px] text-[var(--text-muted)] selectable">
                  {localModel.id}
                  {localModel.hf_repo ? ` · ${localModel.hf_repo}` : ""}
                </div>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                {localModel.capabilities.map((cap) => (
                  <CapabilityPill key={cap} cap={cap} />
                ))}
              </div>
            </div>

            <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 pt-2 border-t border-[var(--border-hairline)] text-[12px]">
              <div>
                <div className="text-[var(--text-faint)]">Architecture</div>
                <div className="font-mono text-[var(--text-primary)]">
                  {localModel.architecture || "—"}
                </div>
              </div>
              <div>
                <div className="text-[var(--text-faint)]">Quantization</div>
                <div className="font-mono text-[var(--text-primary)]">
                  {localModel.quantization || "—"}
                </div>
              </div>
              <div>
                <div className="text-[var(--text-faint)]">File Size</div>
                <div className="font-mono text-[var(--text-primary)]">
                  {formatBytes(localModel.file_size_bytes)}
                </div>
              </div>
              <div>
                <div className="text-[var(--text-faint)]">License</div>
                <div className="font-mono text-[var(--text-primary)]">
                  {localModel.license || "—"}
                </div>
              </div>
            </div>

            <div className="pt-2 border-t border-[var(--border-hairline)] text-[11.5px] font-mono text-[var(--text-muted)] break-all selectable">
              Path: {localModel.file_path}
              {localModel.mmproj_path ? ` · mmproj: ${localModel.mmproj_path}` : ""}
            </div>
          </div>

          <div className="p-6 rounded-2xl studio-card">
            <div className="flex items-center gap-2 text-[12.5px] font-semibold text-[var(--text-primary)] mb-4">
              <FileText size={14} className="text-[var(--text-muted)]" />
              Cached Model Card
            </div>
            {localModel.model_card_md ? (
              <ModelCardMarkdown
                markdown={localModel.model_card_md}
                repoId={localModel.hf_repo}
                offlineMode={offlineMode}
              />
            ) : (
              <div className="text-[13px] text-[var(--text-muted)]">
                No cached README available for this locally imported model.
              </div>
            )}
          </div>
        </div>
      </div>
    );
  }

  if (!card) return null;

  return (
    <div className="flex-1 overflow-y-auto p-6">
      <div className="max-w-[960px] mx-auto space-y-5">
        <div className="flex items-center justify-between">
          <GlassButton
            size="sm"
            material="clear"
            tint={0.35}
            onClick={onBack}
            icon={<ArrowLeft size={14} />}
            iconPosition="start"
          >
            Back to Models
          </GlassButton>
        </div>

        <div className="p-5 rounded-2xl studio-card space-y-3.5">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div className="min-w-0">
              <div className="flex items-center gap-2 flex-wrap">
                <h1 className="text-[20px] font-semibold tracking-tight text-[var(--text-primary)]">
                  {card.name}
                </h1>
                {card.gated && (
                  <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] bg-[var(--warning-soft)] text-[var(--warning)] border border-[var(--warning)]/25">
                    <Lock size={10} />
                    Gated (HF Token required)
                  </span>
                )}
              </div>
              <div className="mt-1 font-mono text-[12px] text-[var(--text-muted)] selectable">
                {card.repo_id}
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2 text-[12px] text-[var(--text-muted)]">
              <span className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-[var(--bg-canvas)] border border-[var(--border-hairline)] font-mono">
                <Download size={12} />
                {formatCompactNumber(card.downloads)}
              </span>
              <span className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-[var(--bg-canvas)] border border-[var(--border-hairline)] font-mono">
                <Heart size={12} />
                {formatCompactNumber(card.likes)}
              </span>
              {card.license && (
                <span className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-[var(--bg-canvas)] border border-[var(--border-hairline)] font-mono">
                  <Scale size={12} />
                  {card.license}
                </span>
              )}
            </div>
          </div>

          {card.capabilities.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5">
              {card.capabilities.map((cap) => (
                <CapabilityPill key={cap} cap={cap} />
              ))}
              {card.mmproj_files.length > 0 && (
                <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10.5px] font-mono bg-[var(--bg-elevated)] border border-[var(--border-hairline)] text-[var(--text-muted)]">
                  <Eye size={10} />
                  Auto-pairs mmproj vision projector
                </span>
              )}
            </div>
          )}

          <div className="px-3.5 py-2.5 rounded-xl bg-[var(--bg-canvas)]/70 border border-[var(--border-hairline)] flex items-center gap-2.5 text-[12px]">
            <Cpu size={14} className="text-indigo-400 shrink-0" />
            <span className="text-[var(--text-muted)]">Your system:</span>
            <span className="font-mono text-[var(--text-primary)] truncate">
              {card.hardware_summary}
            </span>
          </div>
        </div>

        {/* Downloads & Hardware Fit Table */}
        <div className="rounded-2xl studio-card overflow-hidden">
          <div className="px-5 py-3.5 border-b border-[var(--border-hairline)] flex items-center justify-between">
            <div>
              <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                Downloads & Hardware Fit
              </h2>
              <p className="text-[11.5px] text-[var(--text-muted)]">
                Download any available variant regardless of hardware fit or format.
              </p>
            </div>
            <span className="font-mono text-[11px] text-[var(--text-faint)]">
              {card.quants.length}{" "}
              {card.quants.length === 1 ? "variant" : "variants"}
            </span>
          </div>

          {card.quants.length === 0 ? (
            <div className="p-5 flex flex-col sm:flex-row sm:items-center justify-between gap-3">
              <div className="text-[12.5px] text-[var(--text-muted)]">
                No downloadable model files were found in this repository.
              </div>
              {onSearchHub && (
                <GlassButton
                  size="sm"
                  material="clear"
                  tint={0.35}
                  onClick={() => onSearchHub(card.name)}
                  icon={<Search size={12} />}
                  iconPosition="start"
                  className="shrink-0"
                >
                  Search GGUFs
                </GlassButton>
              )}
            </div>
          ) : (
            <div className="divide-y divide-[var(--border-hairline)]">
              {card.quants.map((q) => {
                const isGguf = q.primary_filename
                  .toLowerCase()
                  .endsWith(".gguf");
                const installed = installedModels.find(
                  (m) =>
                    m.id === q.model_id ||
                    (m.hf_repo === card.repo_id &&
                      m.hf_filename === q.primary_filename)
                );
                const installedIsGguf = installed
                  ? installed.file_path.toLowerCase().endsWith(".gguf")
                  : false;
                const activeDl = downloads.find(
                  (d) =>
                    d.model_id === q.model_id &&
                    ["queued", "downloading", "paused", "verifying"].includes(
                      d.status
                    )
                );
                const pct =
                  activeDl && activeDl.bytes_total > 0
                    ? Math.min(
                        100,
                        Math.round(
                          (activeDl.bytes_downloaded / activeDl.bytes_total) *
                            100
                        )
                      )
                    : 0;

                return (
                  <div
                    key={`${q.quant}-${q.primary_filename}`}
                    className="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center justify-between gap-3 hover:bg-[var(--bg-hover)] transition-colors"
                  >
                    <div className="min-w-0 space-y-1">
                      <div className="flex items-center gap-2 flex-wrap">
                        <span className="font-mono text-[13px] font-semibold text-[var(--text-primary)]">
                          {q.quant}
                        </span>
                        {q.recommended && (
                          <span className="px-2 py-0.5 rounded-full text-[10px] font-medium bg-[var(--accent-soft)] text-indigo-400 border border-indigo-400/25">
                            Recommended
                          </span>
                        )}
                        {!isGguf && (
                          <span className="px-2 py-0.5 rounded-full text-[10px] font-mono bg-[var(--warning-soft)] text-[var(--warning)] border border-[var(--warning)]/25">
                            Non-GGUF
                          </span>
                        )}
                        {(q.is_split || (!isGguf && q.files.length > 1)) && (
                          <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md text-[10px] font-mono bg-[var(--bg-elevated)] border border-[var(--border-hairline)] text-[var(--text-muted)]">
                            <Layers size={10} />
                            {q.files.length} {isGguf ? "shards" : "files"}
                          </span>
                        )}
                        {q.mmproj && (
                          <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md text-[10px] font-mono bg-[var(--bg-elevated)] border border-[var(--border-hairline)] text-[var(--text-muted)]">
                            + mmproj ({formatBytes(q.mmproj.size_bytes)})
                          </span>
                        )}
                      </div>
                      <div className="text-[11.5px] font-mono text-[var(--text-faint)] truncate">
                        {q.primary_filename}
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center gap-3 sm:gap-4 shrink-0">
                      <div className="text-right font-mono text-[12px]">
                        <div className="text-[var(--text-primary)]">
                          {formatBytes(q.total_size_bytes)}
                        </div>
                        <div className="text-[10.5px] text-[var(--text-faint)]">
                          ~{formatBytes(q.fit.estimated_ram_bytes)} RAM
                        </div>
                      </div>

                      <FitBadge fit={q.fit} />

                      <div className="w-[190px] flex justify-end">
                        {installed ? (
                          installedIsGguf ? (
                            <GlassButton
                              size="sm"
                              material="tinted"
                              onClick={() => onChatWithModel(installed.id)}
                              icon={<Check size={12} />}
                              iconPosition="start"
                              className="bg-emerald-600 text-white"
                            >
                              Chat
                            </GlassButton>
                          ) : (
                            <span className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full text-[11.5px] font-medium bg-[var(--success-soft)] text-[var(--success)] border border-[var(--success)]/30">
                              <Check size={12} />
                              Downloaded
                            </span>
                          )
                        ) : activeDl ? (
                          <div className="w-full space-y-1">
                            <div className="flex items-center justify-between text-[10.5px] font-mono">
                              <span className="text-[var(--text-secondary)]">
                                {activeDl.status === "verifying"
                                  ? "SHA-256…"
                                  : activeDl.status === "paused"
                                  ? `Paused ${pct}%`
                                  : `${pct}% · ${formatSpeed(
                                      activeDl.speed_bytes_per_sec
                                    )}`}
                              </span>
                              <div className="flex items-center gap-1">
                                {activeDl.status === "paused" ? (
                                  <button
                                    type="button"
                                    title="Resume"
                                    onClick={() => onResumeDownload(activeDl.id)}
                                    className="p-0.5 text-indigo-400 hover:opacity-80"
                                  >
                                    <Play size={11} />
                                  </button>
                                ) : activeDl.status === "downloading" ? (
                                  <button
                                    type="button"
                                    title="Pause"
                                    onClick={() => onPauseDownload(activeDl.id)}
                                    className="p-0.5 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                                  >
                                    <Pause size={11} />
                                  </button>
                                ) : null}
                                <button
                                  type="button"
                                  title="Cancel"
                                  onClick={() => onCancelDownload(activeDl.id)}
                                  className="p-0.5 text-[var(--text-muted)] hover:text-[var(--danger)]"
                                >
                                  <X size={11} />
                                </button>
                              </div>
                            </div>
                            <div className="h-1.5 w-full rounded-full bg-[var(--bg-canvas)] overflow-hidden border border-[var(--border-hairline)]">
                              <div
                                className={`h-full transition-all duration-200 ${
                                  activeDl.status === "paused"
                                    ? "bg-[var(--warning)]"
                                    : "bg-indigo-500"
                                }`}
                                style={{ width: `${pct}%` }}
                              />
                            </div>
                            {activeDl.eta_seconds ? (
                              <div className="text-[10px] font-mono text-[var(--text-faint)] text-right">
                                {formatEta(activeDl.eta_seconds)}
                              </div>
                            ) : null}
                          </div>
                        ) : (
                          <GlassButton
                            size="sm"
                            material="tinted"
                            onClick={() => onPullQuant(card, q)}
                            icon={<Download size={12} />}
                            iconPosition="start"
                            className="bg-indigo-600 text-white"
                          >
                            Download
                          </GlassButton>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          {card.related_gguf_repos && card.related_gguf_repos.length > 0 && (
            <div className="p-5 border-t border-[var(--border-hairline)] space-y-2.5 bg-[var(--bg-canvas)]/35">
              <div className="flex items-center justify-between gap-2 flex-wrap">
                <div className="flex items-center gap-1.5 text-[12px] font-semibold text-[var(--text-primary)]">
                  <Sparkles size={13} className="text-indigo-400" />
                  GGUF Quantization Repositories (Ready to Run in Chat)
                </div>
                <div className="flex items-center gap-2">
                  <span className="font-mono text-[11px] text-[var(--text-faint)]">
                    {card.related_gguf_repos.length} found
                  </span>
                  {onSearchHub && (
                    <GlassButton
                      size="sm"
                      material="clear"
                      tint={0.35}
                      onClick={() => onSearchHub(card.name)}
                      icon={<Search size={11} />}
                      iconPosition="start"
                    >
                      More GGUFs
                    </GlassButton>
                  )}
                </div>
              </div>
              <div className="rounded-xl border border-[var(--border-hairline)] divide-y divide-[var(--border-hairline)] overflow-hidden bg-[var(--bg-card)]">
                {card.related_gguf_repos.map((repo) => {
                  const isOfficial =
                    card.author.length > 0 &&
                    repo.author.toLowerCase() === card.author.toLowerCase();
                  return (
                    <div
                      key={repo.repo_id}
                      className="px-4 py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-3 hover:bg-[var(--bg-hover)] transition-colors"
                    >
                      <div className="min-w-0 space-y-1">
                        <div className="flex items-center gap-2 flex-wrap">
                          <span className="text-[13px] font-semibold text-[var(--text-primary)] truncate">
                            {repo.name}
                          </span>
                          {isOfficial && (
                            <span className="px-2 py-0.5 rounded-full text-[10px] font-medium bg-[var(--accent-soft)] text-indigo-400 border border-indigo-400/25">
                              Official
                            </span>
                          )}
                          {repo.gated && (
                            <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-full text-[10px] bg-[var(--warning-soft)] text-[var(--warning)] border border-[var(--warning)]/25">
                              <Lock size={9} />
                              Gated
                            </span>
                          )}
                        </div>
                        <div className="flex items-center gap-2 flex-wrap text-[11.5px] font-mono text-[var(--text-faint)]">
                          <span className="truncate">{repo.repo_id}</span>
                          <span>·</span>
                          <span className="inline-flex items-center gap-1">
                            <Download size={10} />
                            {formatCompactNumber(repo.downloads)}
                          </span>
                          <span className="inline-flex items-center gap-1">
                            <Heart size={10} />
                            {formatCompactNumber(repo.likes)}
                          </span>
                        </div>
                      </div>

                      {onSelectRepo && (
                        <GlassButton
                          size="sm"
                          material="tinted"
                          onClick={() => onSelectRepo(repo.repo_id)}
                          icon={<ArrowUpRight size={12} />}
                          iconPosition="end"
                          className="bg-indigo-600 text-white shrink-0"
                        >
                          View GGUFs
                        </GlassButton>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>

        <div className="p-6 rounded-2xl studio-card">
          <div className="flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)] mb-4 pb-2.5 border-b border-[var(--border-hairline)]">
            <FileText size={14} className="text-[var(--text-muted)]" />
            Model Card (README.md)
          </div>
          {card.readme_md ? (
            <ModelCardMarkdown
              markdown={card.readme_md}
              repoId={card.repo_id}
              offlineMode={offlineMode}
            />
          ) : (
            <div className="text-[12.5px] text-[var(--text-muted)]">
              No README documentation provided by the upstream repository.
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
