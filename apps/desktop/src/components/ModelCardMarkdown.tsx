import React, { useMemo } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import rehypeHighlight from "rehype-highlight";

type RehypePlugins = NonNullable<
  React.ComponentProps<typeof ReactMarkdown>["rehypePlugins"]
>;

interface HastNode {
  type?: string;
  tagName?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
}

const HF_BLOB_URL_RE =
  /^(https:\/\/huggingface\.co\/[^/]+\/[^/]+)\/blob\/(.+)$/i;

/**
 * Resolve a Markdown/HTML URL found inside a Hugging Face Model Card README.
 * - Image/media assets (`kind = "resolve"`) point to `/resolve/main/...`
 * - Hyperlinks (`kind = "blob"`) point to `/blob/main/...`
 */
export function resolveHfUrl(
  raw: string,
  repoId?: string | null,
  kind: "resolve" | "blob" = "resolve"
): string {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.startsWith("#")) return trimmed;

  if (trimmed.startsWith("//")) {
    return `https:${trimmed}`;
  }

  if (/^https?:\/\//i.test(trimmed)) {
    if (kind === "resolve") {
      const match = trimmed.match(HF_BLOB_URL_RE);
      if (match) {
        return `${match[1]}/resolve/${match[2]}`;
      }
    }
    return trimmed;
  }

  // Leave other explicit schemes (mailto:, data:, javascript:, etc.) untouched
  // so rehype-sanitize can enforce its protocol allowlist.
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed)) {
    return trimmed;
  }

  const cleanRepo = repoId?.trim().replace(/^\/+|\/+$/g, "");
  if (!cleanRepo) return trimmed;

  if (trimmed.startsWith(`/${cleanRepo}/`)) {
    const absolute = `https://huggingface.co${trimmed}`;
    if (kind === "resolve") {
      const match = absolute.match(HF_BLOB_URL_RE);
      if (match) return `${match[1]}/resolve/${match[2]}`;
    }
    return absolute;
  }

  const relativePath = trimmed.replace(/^\/+/, "");
  try {
    return new URL(
      relativePath,
      `https://huggingface.co/${cleanRepo}/${kind}/main/`
    ).toString();
  } catch {
    return trimmed;
  }
}

function resolveSrcSet(srcSet: string, repoId?: string | null): string {
  return srcSet
    .split(",")
    .map((entry) => {
      const trimmed = entry.trim();
      if (!trimmed) return trimmed;
      const parts = trimmed.split(/\s+/);
      parts[0] = resolveHfUrl(parts[0], repoId, "resolve");
      return parts.join(" ");
    })
    .join(", ");
}

function walkHast(node: HastNode, visitor: (el: HastNode) => void): void {
  if (node.type === "element") {
    visitor(node);
  }
  if (Array.isArray(node.children)) {
    for (const child of node.children) {
      walkHast(child, visitor);
    }
  }
}

function createRehypeResolveHfUrls(repoId?: string | null) {
  return () => (tree: HastNode) => {
    walkHast(tree, (el) => {
      const props = el.properties;
      if (!props) return;

      if (el.tagName === "img") {
        if (typeof props.src === "string") {
          props.src = resolveHfUrl(props.src, repoId, "resolve");
        }
      } else if (el.tagName === "source") {
        if (typeof props.src === "string") {
          props.src = resolveHfUrl(props.src, repoId, "resolve");
        }
        if (typeof props.srcSet === "string") {
          props.srcSet = resolveSrcSet(props.srcSet, repoId);
        } else if (typeof props.srcset === "string") {
          props.srcSet = resolveSrcSet(props.srcset, repoId);
          delete props.srcset;
        }
      } else if (el.tagName === "a") {
        if (typeof props.href === "string") {
          props.href = resolveHfUrl(props.href, repoId, "blob");
        }
      }
    });
  };
}

const modelCardSanitizeSchema = {
  ...defaultSchema,
  tagNames: Array.from(
    new Set([
      ...(defaultSchema.tagNames ?? []),
      "picture",
      "source",
      "details",
      "summary",
      "kbd",
      "sub",
      "sup",
      "mark",
      "figure",
      "figcaption",
    ])
  ),
  attributes: {
    ...defaultSchema.attributes,
    "*": [
      ...(defaultSchema.attributes?.["*"] ?? []),
      "align",
      "dir",
      "title",
    ],
    div: [...(defaultSchema.attributes?.div ?? []), "align"],
    p: [...(defaultSchema.attributes?.p ?? []), "align"],
    h1: [...(defaultSchema.attributes?.h1 ?? []), "align"],
    h2: [...(defaultSchema.attributes?.h2 ?? []), "align"],
    h3: [...(defaultSchema.attributes?.h3 ?? []), "align"],
    h4: [...(defaultSchema.attributes?.h4 ?? []), "align"],
    img: [
      ...(defaultSchema.attributes?.img ?? []),
      "src",
      "alt",
      "title",
      "width",
      "height",
      "align",
      "loading",
    ],
    source: ["src", "srcSet", "media", "type"],
    a: [...(defaultSchema.attributes?.a ?? []), "href", "title", "target", "rel"],
    td: [
      ...(defaultSchema.attributes?.td ?? []),
      "align",
      "colSpan",
      "rowSpan",
      "width",
    ],
    th: [
      ...(defaultSchema.attributes?.th ?? []),
      "align",
      "colSpan",
      "rowSpan",
      "width",
    ],
    details: ["open"],
  },
  protocols: {
    ...defaultSchema.protocols,
    href: ["http", "https", "mailto"],
    src: ["http", "https"],
    srcSet: ["http", "https"],
  },
};

interface ModelCardMarkdownProps {
  markdown: string;
  repoId?: string | null;
  offlineMode?: boolean;
}

export const ModelCardMarkdown: React.FC<ModelCardMarkdownProps> = ({
  markdown,
  repoId,
  offlineMode = false,
}) => {
  const rehypePlugins = useMemo<RehypePlugins>(
    () => [
      rehypeRaw,
      createRehypeResolveHfUrls(repoId),
      [rehypeSanitize, modelCardSanitizeSchema],
      rehypeHighlight,
    ],
    [repoId]
  );

  return (
    <div className="case-markdown case-model-card selectable">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        rehypePlugins={rehypePlugins}
        components={{
          a: ({ href, children, ...props }) => {
            const isHash = !href || href.startsWith("#");
            return (
              <a
                {...props}
                href={href}
                target={isHash ? undefined : "_blank"}
                rel={isHash ? undefined : "noopener noreferrer"}
              >
                {children}
              </a>
            );
          },
          img: ({ src, alt, ...props }) => {
            if (
              offlineMode &&
              src &&
              (src.startsWith("http://") || src.startsWith("https://"))
            ) {
              return (
                <span className="inline-flex items-center px-2 py-0.5 rounded bg-[var(--bg-canvas)] border border-[var(--border-hairline)] text-[11px] font-mono text-[var(--text-muted)]">
                  [Remote image hidden in Offline Mode{alt ? `: ${alt}` : ""}]
                </span>
              );
            }
            return <img {...props} src={src} alt={alt ?? ""} loading="lazy" />;
          },
          table: ({ children, ...props }) => (
            <div className="my-3.5 overflow-x-auto">
              <table {...props}>{children}</table>
            </div>
          ),
        }}
      >
        {markdown}
      </ReactMarkdown>
    </div>
  );
};
