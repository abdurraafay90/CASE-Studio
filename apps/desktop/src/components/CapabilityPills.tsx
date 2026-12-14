import React from "react";
import { Eye, Brain, Wrench, Sparkles, Database } from "lucide-react";
import type { FitEstimate, FitTier } from "@/lib/api";

export const CapabilityPill: React.FC<{ cap: string }> = ({ cap }) => {
  const key = cap.toLowerCase();
  if (key === "chat") return null;

  const config: Record<
    string,
    { label: string; icon: React.ReactNode; classes: string }
  > = {
    vision: {
      label: "Vision",
      icon: <Eye size={10} />,
      classes: "bg-[#5B8DEF]/12 text-[#7AA2F7] border-[#5B8DEF]/25",
    },
    reasoning: {
      label: "Reasoning",
      icon: <Brain size={10} />,
      classes: "bg-[#A78BFA]/12 text-[#C4B5FD] border-[#A78BFA]/25",
    },
    tools: {
      label: "Tools",
      icon: <Wrench size={10} />,
      classes: "bg-[#34D399]/10 text-[#34D399] border-[#34D399]/25",
    },
    embed: {
      label: "Embed",
      icon: <Database size={10} />,
      classes: "bg-[#FBBF24]/10 text-[#FBBF24] border-[#FBBF24]/25",
    },
    custom: {
      label: "Custom",
      icon: <Sparkles size={10} />,
      classes: "bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent)]/30",
    },
  };

  const entry = config[key] ?? {
    label: cap,
    icon: null,
    classes:
      "bg-[var(--bg-elevated)] text-[var(--text-muted)] border-[var(--border-hairline)]",
  };

  return (
    <span
      className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[10.5px] font-medium border ${entry.classes}`}
    >
      {entry.icon}
      {entry.label}
    </span>
  );
};

export const FitBadge: React.FC<{ fit?: FitEstimate | null; compact?: boolean }> = ({
  fit,
  compact = false,
}) => {
  if (!fit) return null;

  const styles: Record<FitTier, { text: string; dot: string; label: string }> = {
    comfortable: {
      text: "bg-[var(--success-soft)] text-[var(--success)] border-[var(--success)]/25",
      dot: "bg-[var(--success)]",
      label: "Fits comfortably",
    },
    tight: {
      text: "bg-[var(--warning-soft)] text-[var(--warning)] border-[var(--warning)]/25",
      dot: "bg-[var(--warning)]",
      label: "Tight fit",
    },
    too_large: {
      text: "bg-[var(--danger-soft)] text-[var(--danger)] border-[var(--danger)]/25",
      dot: "bg-[var(--danger)]",
      label: "May not fit",
    },
  };

  const style = styles[fit.tier] ?? styles.tight;

  return (
    <span
      title={fit.explanation || fit.label}
      className={`inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[11px] font-medium border ${style.text}`}
    >
      <span className={`h-1.5 w-1.5 rounded-full ${style.dot}`} />
      {compact ? style.label.replace("Fits ", "") : style.label}
    </span>
  );
};
