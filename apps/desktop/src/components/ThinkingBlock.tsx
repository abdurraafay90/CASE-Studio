import React, { useEffect, useRef, useState } from "react";
import { ChevronRight, ChevronDown, Brain } from "lucide-react";

interface ThinkingBlockProps {
  reasoning: string;
  isStreamingThinking?: boolean;
  hasFinalContent?: boolean;
  durationSeconds?: number | null;
}

export const ThinkingBlock: React.FC<ThinkingBlockProps> = ({
  reasoning,
  isStreamingThinking = false,
  hasFinalContent = false,
  durationSeconds = null,
}) => {
  const [expanded, setExpanded] = useState(isStreamingThinking);
  const userToggledRef = useRef(false);

  useEffect(() => {
    if (userToggledRef.current) return;
    if (isStreamingThinking && !hasFinalContent) {
      setExpanded(true);
    } else if (hasFinalContent) {
      setExpanded(false);
    }
  }, [isStreamingThinking, hasFinalContent]);

  if (!reasoning.trim() && !isStreamingThinking) return null;

  const label = isStreamingThinking
    ? "Reasoning…"
    : durationSeconds != null && durationSeconds > 0
    ? `Thought for ${durationSeconds.toFixed(1)}s`
    : "Thought process";

  return (
    <div className="mb-3 rounded-xl bg-[var(--thinking-bg)] border border-[var(--border-hairline)] backdrop-blur-md overflow-hidden">
      <button
        type="button"
        onClick={() => {
          userToggledRef.current = true;
          setExpanded((v) => !v);
        }}
        className="w-full px-3.5 py-2 flex items-center justify-between text-left text-[11.5px] font-mono text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition-colors"
      >
        <span className="flex items-center gap-2">
          <Brain
            size={13}
            className={
              isStreamingThinking
                ? "text-indigo-400 animate-pulse-subtle"
                : "text-[var(--text-faint)]"
            }
          />
          <span>{label}</span>
        </span>
        {expanded ? (
          <ChevronDown size={13} className="text-[var(--text-faint)]" />
        ) : (
          <ChevronRight size={13} className="text-[var(--text-faint)]" />
        )}
      </button>

      {expanded && (
        <div className="px-3.5 py-2.5 border-t border-[var(--border-hairline)] text-[12px] font-mono leading-relaxed text-[var(--text-muted)] whitespace-pre-wrap break-words selectable max-h-[300px] overflow-y-auto">
          {reasoning}
          {isStreamingThinking && (
            <span className="inline-block w-1.5 h-3.5 ml-0.5 align-middle bg-indigo-400 animate-pulse-subtle" />
          )}
        </div>
      )}
    </div>
  );
};
