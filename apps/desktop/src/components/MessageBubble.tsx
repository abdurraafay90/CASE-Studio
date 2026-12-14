import React, { useMemo, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import { Check, Copy, RotateCcw } from "lucide-react";
import type { MessageMetrics, MessageRecord } from "@/lib/api";
import { ThinkingBlock } from "./ThinkingBlock";
import { toast } from "@/components/liquid-glass/glass-toast";

interface CodeBlockProps {
  className?: string;
  children?: React.ReactNode;
}

function extractText(node: React.ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(extractText).join("");
  if (React.isValidElement<{ children?: React.ReactNode }>(node)) {
    return extractText(node.props.children);
  }
  return "";
}

const CodePre: React.FC<CodeBlockProps> = ({ children }) => {
  const [copied, setCopied] = useState(false);

  const { language, rawCode } = useMemo(() => {
    let lang = "text";
    if (
      React.isValidElement<{ className?: string; children?: React.ReactNode }>(
        children
      )
    ) {
      const cls = children.props.className || "";
      const match = cls.match(/language-([a-zA-Z0-9_+-]+)/);
      if (match) lang = match[1];
    }
    return {
      language: lang,
      rawCode: extractText(children).replace(/\n$/, ""),
    };
  }, [children]);

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(rawCode);
      setCopied(true);
      toast.success("Code copied to clipboard");
      setTimeout(() => setCopied(false), 1600);
    } catch {
      // ignore
    }
  };

  return (
    <div className="my-3.5 rounded-xl border border-[var(--border-hairline)] bg-[var(--code-bg)] overflow-hidden shadow-sm">
      <div className="h-9 px-3.5 bg-[var(--code-header)] border-b border-[var(--border-hairline)] flex items-center justify-between select-none">
        <span className="font-mono text-[11.5px] text-[var(--text-muted)] lowercase">
          {language}
        </span>
        <button
          type="button"
          onClick={() => void handleCopy()}
          className="h-6 px-2 rounded-lg border border-[var(--border-hairline)] bg-white/5 hover:bg-white/12 inline-flex items-center gap-1.5 text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition-colors"
        >
          {copied ? (
            <>
              <Check size={11} className="text-[var(--success)]" />
              <span className="text-[var(--success)]">Copied</span>
            </>
          ) : (
            <>
              <Copy size={11} />
              <span>Copy</span>
            </>
          )}
        </button>
      </div>
      <pre className="p-4 overflow-x-auto text-[12.5px] leading-relaxed font-mono m-0 selectable">
        {children}
      </pre>
    </div>
  );
};

interface MessageBubbleProps {
  message: MessageRecord;
  modelLabel?: string;
  isStreaming?: boolean;
  isStreamingThinking?: boolean;
  thinkingDurationSec?: number | null;
  canRegenerate?: boolean;
  onRegenerate?: () => void;
}

function formatTelemetry(metrics?: MessageMetrics | null): string | null {
  if (!metrics) return null;
  const parts: string[] = [];
  if (metrics.tok_per_sec != null && metrics.tok_per_sec > 0) {
    parts.push(`${metrics.tok_per_sec.toFixed(1)} tok/s`);
  }
  if (metrics.ttft_ms != null && metrics.ttft_ms > 0) {
    parts.push(`${(metrics.ttft_ms / 1000).toFixed(2)}s TTFT`);
  }
  if (metrics.eval_tokens != null && metrics.eval_tokens > 0) {
    parts.push(`${metrics.eval_tokens} tok`);
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

export const MessageBubble: React.FC<MessageBubbleProps> = ({
  message,
  modelLabel,
  isStreaming = false,
  isStreamingThinking = false,
  thinkingDurationSec = null,
  canRegenerate = false,
  onRegenerate,
}) => {
  const [copied, setCopied] = useState(false);
  const isUser = message.role === "user";

  const handleCopyMessage = async () => {
    try {
      await navigator.clipboard.writeText(message.content);
      setCopied(true);
      toast.success("Response copied");
      setTimeout(() => setCopied(false), 1600);
    } catch {
      // ignore
    }
  };

  if (isUser) {
    return (
      <div className="flex justify-end py-2">
        <div className="max-w-[82%] rounded-2xl bg-[var(--user-bubble)] border border-[var(--border-strong)]/60 backdrop-blur-md px-4 py-2.5 shadow-[inset_0_1px_0_rgba(255,255,255,0.12)]">
          {message.images && message.images.length > 0 && (
            <div className="flex flex-wrap gap-2 mb-2">
              {message.images.map((img, i) => {
                const src = img.startsWith("data:")
                  ? img
                  : `data:image/png;base64,${img}`;
                return (
                  <img
                    key={i}
                    src={src}
                    alt={`Attachment ${i + 1}`}
                    className="h-24 w-24 object-cover rounded-xl border border-[var(--border-hairline)]"
                  />
                );
              })}
            </div>
          )}
          <div className="text-[14px] leading-relaxed text-[var(--text-primary)] whitespace-pre-wrap break-words selectable">
            {message.content}
          </div>
        </div>
      </div>
    );
  }

  const telemetry = formatTelemetry(message.metrics);

  return (
    <div className="group py-3">
      {/* LM Studio-style subtle model identifier above assistant message */}
      {modelLabel && (
        <div className="mb-1.5 font-mono text-[11.5px] font-medium text-[var(--text-muted)]">
          {modelLabel}
        </div>
      )}

      {message.reasoning && (
        <ThinkingBlock
          reasoning={message.reasoning}
          isStreamingThinking={isStreamingThinking}
          hasFinalContent={message.content.length > 0}
          durationSeconds={thinkingDurationSec}
        />
      )}

      <div className="case-markdown selectable">
        <ReactMarkdown
          remarkPlugins={[remarkGfm]}
          rehypePlugins={[rehypeHighlight]}
          components={{
            pre: ({ children }) => <CodePre>{children}</CodePre>,
          }}
        >
          {message.content || ""}
        </ReactMarkdown>
        {isStreaming && !isStreamingThinking && (
          <span className="inline-block w-1.5 h-4 ml-0.5 align-middle bg-indigo-400 animate-pulse-subtle" />
        )}
      </div>

      {/* LM Studio-style quiet icon action bar + mono telemetry */}
      {!isStreaming && (telemetry || message.content) && (
        <div className="mt-2.5 flex items-center justify-between gap-3 min-h-[24px]">
          <div className="flex items-center gap-1.5">
            {canRegenerate && onRegenerate && (
              <button
                type="button"
                onClick={onRegenerate}
                title="Regenerate response"
                className="h-6.5 w-6.5 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] inline-flex items-center justify-center transition-colors"
              >
                <RotateCcw size={13} />
              </button>
            )}
            <button
              type="button"
              onClick={() => void handleCopyMessage()}
              title="Copy response"
              className="h-6.5 w-6.5 rounded-lg text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] inline-flex items-center justify-center transition-colors"
            >
              {copied ? (
                <Check size={13} className="text-[var(--success)]" />
              ) : (
                <Copy size={13} />
              )}
            </button>
          </div>

          {telemetry && (
            <div className="font-mono text-[11px] text-[var(--text-faint)]">
              {telemetry}
            </div>
          )}
        </div>
      )}
    </div>
  );
};
