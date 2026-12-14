import React, { useEffect, useRef } from "react";
import {
  Compass,
  Loader2,
  AlertCircle,
  Sparkles,
  PanelLeftOpen,
  PanelRightOpen,
  PanelRightClose,
  ArrowDownToLine,
} from "lucide-react";
import type {
  ChatRecord,
  DownloadRecord,
  MessageRecord,
  ModelRecord,
  PresetRecord,
} from "@/lib/api";
import { MessageBubble } from "@/components/MessageBubble";
import { Composer } from "@/components/Composer";
import {
  GlassButton,
  GlassButtonGroup,
  GlassButtonGroupItem,
  GlassButtonGroupSeparator,
} from "@/components/liquid-glass";

const STARTER_PROMPTS = [
  "Write a Hello World program in Rust with idiomatic error handling",
  "Explain how KV cache quantization affects local LLM memory",
  "Review a SQL schema for indexing and normalization pitfalls",
  "Draft a concise architectural decision record (ADR) template",
];

interface ChatViewProps {
  chat: ChatRecord | null;
  messages: MessageRecord[];
  models: ModelRecord[];
  presets: PresetRecord[];
  downloads: DownloadRecord[];
  selectedModelId: string;
  onSelectModel: (id: string) => void;
  onOpenDiscover: () => void;
  onOpenDownloads: () => void;
  sidebarOpen: boolean;
  onToggleSidebar: () => void;
  inspectorOpen: boolean;
  onToggleInspector: () => void;
  isStreaming: boolean;
  streamStatus: string | null;
  streamingThinking: boolean;
  thinkingDurationSec: number | null;
  streamError: string | null;
  isNamingChat?: boolean;
  onAutoNameChat?: () => void;
  onSendMessage: (content: string, images: string[]) => void;
  onRegenerate: () => void;
  onStopGeneration: () => void;
  engineInstalled: boolean;
}

export const ChatView: React.FC<ChatViewProps> = ({
  chat,
  messages,
  models,
  presets,
  downloads,
  selectedModelId,
  onSelectModel,
  onOpenDiscover,
  onOpenDownloads,
  sidebarOpen,
  onToggleSidebar,
  inspectorOpen,
  onToggleInspector,
  isStreaming,
  streamStatus,
  streamingThinking,
  thinkingDurationSec,
  streamError,
  isNamingChat = false,
  onAutoNameChat,
  onSendMessage,
  onRegenerate,
  onStopGeneration,
  engineInstalled,
}) => {
  const scrollContainerRef = useRef<HTMLDivElement>(null);
  const autoScrollRef = useRef(true);

  const handleScroll = () => {
    const el = scrollContainerRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    autoScrollRef.current = distanceFromBottom < 80;
  };

  useEffect(() => {
    const el = scrollContainerRef.current;
    if (!el || !autoScrollRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [messages, isStreaming, streamStatus]);

  const hasModels = models.length > 0 || presets.length > 0;
  const isEmpty = messages.length === 0;
  const activeDownloadsCount = downloads.filter((d) =>
    ["queued", "downloading", "verifying"].includes(d.status)
  ).length;

  return (
    <div className="relative isolate flex-1 flex flex-col min-h-0 bg-[var(--bg-canvas)] overflow-hidden">
      {/* Subtle atmospheric color fields behind the stage so clear WebGL2 glass controls bend real depth */}
      <div aria-hidden className="pointer-events-none absolute inset-0 -z-10 overflow-hidden">
        <span
          className="absolute -top-28 left-1/4 h-72 w-96 rounded-full opacity-20 dark:opacity-18"
          style={{
            background:
              "radial-gradient(circle, rgba(91, 108, 249, 0.55) 0%, transparent 70%)",
          }}
        />
        <span
          className="absolute bottom-12 right-1/5 h-64 w-80 rounded-full opacity-15 dark:opacity-14"
          style={{
            background:
              "radial-gradient(circle, rgba(14, 165, 233, 0.45) 0%, transparent 72%)",
          }}
        />
      </div>

      {/* LM Studio-style Chat Header Bar */}
      <div className="relative z-10 h-12 shrink-0 px-4 border-b border-[var(--border-hairline)] flex items-center justify-between gap-3 bg-[var(--bg-canvas)]/55 backdrop-blur-md">
        <div className="flex items-center gap-2 min-w-0">
          {!sidebarOpen && (
            <GlassButton
              size="sm"
              material="clear"
              tint={0.35}
              aria-label="Open sidebar"
              title="Expand sidebar (Ctrl+B)"
              onClick={onToggleSidebar}
              className="w-8 !px-0"
            >
              <PanelLeftOpen size={14} />
            </GlassButton>
          )}
        </div>

        {/* Centered Chat Title with one-click LLM auto-naming */}
        <div className="flex items-center gap-1.5 min-w-0 max-w-[55%]">
          <span className="truncate text-[13px] font-medium text-[var(--text-primary)]">
            {chat?.title || "Unnamed Chat"}
          </span>
          {chat && messages.length > 0 && onAutoNameChat && (
            <button
              type="button"
              disabled={isNamingChat || isStreaming}
              onClick={onAutoNameChat}
              title="Auto-name chat using active model"
              className="h-6 w-6 rounded-lg text-[var(--text-muted)] hover:text-indigo-400 hover:bg-[var(--bg-hover)] inline-flex items-center justify-center shrink-0 transition-colors disabled:opacity-40"
            >
              {isNamingChat ? (
                <Loader2 size={12} className="animate-spin text-indigo-400" />
              ) : (
                <Sparkles size={12} />
              )}
            </button>
          )}
        </div>

        {/* Top-Right LM Studio Actions: Downloads + Inspector Toggle */}
        <div className="flex items-center gap-2 shrink-0">
          <GlassButtonGroup
            aria-label="Chat workspace controls"
            size="sm"
            material="clear"
          >
            <GlassButtonGroupItem
              aria-label="Downloads"
              title="Downloads queue"
              onClick={onOpenDownloads}
            >
              <span className="relative inline-flex items-center justify-center">
                <ArrowDownToLine size={14} />
                {activeDownloadsCount > 0 && (
                  <span className="absolute -top-1.5 -right-2 h-3.5 min-w-3.5 px-1 rounded-full bg-indigo-500 text-[9px] font-mono text-white flex items-center justify-center">
                    {activeDownloadsCount}
                  </span>
                )}
              </span>
            </GlassButtonGroupItem>
            <GlassButtonGroupSeparator />
            <GlassButtonGroupItem
              aria-label={inspectorOpen ? "Hide inspector" : "Show inspector"}
              title={inspectorOpen ? "Hide model parameters panel" : "Show model parameters panel"}
              onClick={onToggleInspector}
            >
              {inspectorOpen ? (
                <PanelRightClose size={14} className="text-indigo-400" />
              ) : (
                <PanelRightOpen size={14} />
              )}
            </GlassButtonGroupItem>
          </GlassButtonGroup>
        </div>
      </div>

      {/* Scrollable centered conversation canvas */}
      <div
        ref={scrollContainerRef}
        onScroll={handleScroll}
        className="flex-1 overflow-y-auto px-5"
      >
        <div className="max-w-[780px] mx-auto w-full min-h-full flex flex-col">
          {isEmpty ? (
            <div className="relative isolate flex-1 flex flex-col items-center justify-center py-12 text-center">
              {/* Subtle refractive fine grid behind welcome hero (inspired by Liquid Glass docs) */}
              <div
                aria-hidden
                className="pointer-events-none absolute top-1/2 left-1/2 -z-10 h-64 w-[460px] -translate-x-1/2 -translate-y-1/2 opacity-40 dark:opacity-25"
                style={{
                  backgroundImage:
                    "linear-gradient(to right, var(--border-hairline) 1px, transparent 1px), linear-gradient(to bottom, var(--border-hairline) 1px, transparent 1px)",
                  backgroundSize: "36px 36px",
                  maskImage:
                    "radial-gradient(ellipse 60% 60% at 50% 50%, #000 20%, transparent 80%)",
                  WebkitMaskImage:
                    "radial-gradient(ellipse 60% 60% at 50% 50%, #000 20%, transparent 80%)",
                }}
              />

              <div className="h-12 w-12 rounded-2xl studio-card flex items-center justify-center mb-4 shadow-lg">
                <Sparkles size={20} className="text-indigo-400" />
              </div>

              <h1 className="text-[22px] font-semibold tracking-tight text-[var(--text-primary)]">
                {hasModels ? "What are we building?" : "Welcome to Case Studio"}
              </h1>

              <p className="mt-1.5 text-[13px] text-[var(--text-muted)] max-w-[440px]">
                {hasModels
                  ? "Private local LLM workspace with OpenAI & Ollama API compatibility."
                  : "Pull your first GGUF model from the curated shelf or Hugging Face to start chatting locally."}
              </p>

              {!hasModels ? (
                <div className="mt-6">
                  <GlassButton
                    size="lg"
                    material="tinted"
                    onClick={onOpenDiscover}
                    icon={<Compass size={16} />}
                    iconPosition="start"
                    className="bg-indigo-600 text-white"
                  >
                    Discover Starter Models
                  </GlassButton>
                </div>
              ) : (
                <div className="mt-7 grid grid-cols-1 sm:grid-cols-2 gap-2.5 w-full max-w-[620px]">
                  {STARTER_PROMPTS.map((prompt) => (
                    <button
                      key={prompt}
                      type="button"
                      disabled={!engineInstalled || isStreaming}
                      onClick={() => onSendMessage(prompt, [])}
                      className="px-4 py-3 rounded-2xl studio-card hover:bg-[var(--bg-hover)] hover:border-[var(--border-strong)] text-left text-[12.5px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-all flex items-start gap-2.5 disabled:opacity-50"
                    >
                      <Sparkles
                        size={13}
                        className="text-indigo-400 shrink-0 mt-0.5"
                      />
                      <span className="line-clamp-2 leading-snug">{prompt}</span>
                    </button>
                  ))}
                </div>
              )}
            </div>
          ) : (
            <div className="py-6 space-y-2">
              {messages.map((msg, idx) => {
                const isLast = idx === messages.length - 1;
                const isLastAssistant = isLast && msg.role === "assistant";
                return (
                  <MessageBubble
                    key={msg.id}
                    message={msg}
                    modelLabel={selectedModelId || undefined}
                    isStreaming={isStreaming && isLastAssistant}
                    isStreamingThinking={
                      isStreaming && isLastAssistant && streamingThinking
                    }
                    thinkingDurationSec={
                      isLastAssistant ? thinkingDurationSec : null
                    }
                    canRegenerate={isLastAssistant && !isStreaming}
                    onRegenerate={onRegenerate}
                  />
                );
              })}

              {streamStatus && (
                <div className="py-2 flex items-center gap-2 text-[12px] font-mono text-[var(--text-muted)]">
                  <Loader2 size={13} className="animate-spin text-indigo-400" />
                  <span>{streamStatus}</span>
                </div>
              )}

              {streamError && (
                <div className="my-2 px-3.5 py-2.5 rounded-xl bg-[var(--danger-soft)] border border-[var(--danger)]/30 text-[12.5px] text-[var(--danger)] flex items-start gap-2 selectable">
                  <AlertCircle size={15} className="shrink-0 mt-0.5" />
                  <span>{streamError}</span>
                </div>
              )}
            </div>
          )}
        </div>
      </div>

      {/* Bottom anchored LM Studio floating glass composer */}
      <div className="shrink-0 px-5 pb-4 pt-2 bg-gradient-to-t from-[var(--bg-canvas)] via-[var(--bg-canvas)]/90 to-transparent">
        <div className="max-w-[780px] mx-auto w-full">
          <Composer
            models={models}
            presets={presets}
            selectedModelId={selectedModelId}
            onSelectModel={onSelectModel}
            onOpenDiscover={onOpenDiscover}
            inspectorOpen={inspectorOpen}
            onToggleInspector={onToggleInspector}
            isStreaming={isStreaming}
            disabled={!engineInstalled}
            onSend={onSendMessage}
            onStop={onStopGeneration}
          />
        </div>
      </div>
    </div>
  );
};
