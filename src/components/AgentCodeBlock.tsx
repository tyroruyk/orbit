import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Check, Copy } from "lucide-react";

type AgentCodeBlockProps = {
  className?: string;
  children?: ReactNode;
};

function extractText(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") {
    return String(node);
  }
  if (Array.isArray(node)) {
    return node.map(extractText).join("");
  }
  if (node && typeof node === "object" && "props" in node) {
    const props = (node as { props?: { children?: ReactNode } }).props;
    return extractText(props?.children);
  }
  return "";
}

/**
 * Renders a fenced markdown code block with a language label and one-click
 * copy button. Inline `code` spans are rendered plainly.
 */
export default function AgentCodeBlock({
  className,
  children,
}: AgentCodeBlockProps) {
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    },
    []
  );

  const match = /language-([^\s]+)/.exec(className ?? "");
  const text = extractText(children);
  const isBlock = Boolean(match) || text.includes("\n");

  const handleCopy = useCallback(async () => {
    try {
      await navigator.clipboard.writeText(text.replace(/\n$/, ""));
      setCopied(true);
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
      timerRef.current = window.setTimeout(() => {
        setCopied(false);
        timerRef.current = null;
      }, 1500);
    } catch {
      // Clipboard may be unavailable; fail quietly.
    }
  }, [text]);

  if (!isBlock) {
    return <code className={className}>{children}</code>;
  }

  const language = match?.[1] ?? "code";

  return (
    <div className="agent-code-block">
      <div className="agent-code-header">
        <span className="agent-code-lang">{language}</span>
        <button
          type="button"
          className="agent-code-copy"
          onClick={() => void handleCopy()}
          title="Copy code"
          aria-label="Copy code"
        >
          {copied ? <Check size={12} /> : <Copy size={12} />}
          <span>{copied ? "Copied" : "Copy"}</span>
        </button>
      </div>
      <pre className="agent-code-pre">
        <code className={className}>{children}</code>
      </pre>
    </div>
  );
}
