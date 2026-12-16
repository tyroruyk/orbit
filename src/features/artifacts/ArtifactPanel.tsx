import { memo, useCallback, useEffect, useMemo, useState } from "react";
import {
  Check,
  Code2,
  Copy,
  Download,
  Eye,
  FileCode,
  FileText,
  GitBranch,
  Globe,
  Image as ImageIcon,
  X,
} from "lucide-react";
import {
  artifactFileExtension,
  artifactKindLabel,
  type ArtifactItem,
  type ArtifactKind,
} from "../../lib/artifacts";
import { MarkdownBody } from "../console/MessageItem";

type ArtifactPanelProps = {
  artifact: ArtifactItem;
  onClose: () => void;
};

type ViewMode = "preview" | "code";

function ArtifactKindIcon({ kind }: { kind: ArtifactKind }) {
  switch (kind) {
    case "html":
      return <Globe size={14} />;
    case "svg":
      return <ImageIcon size={14} />;
    case "mermaid":
      return <GitBranch size={14} />;
    case "markdown":
      return <FileText size={14} />;
    case "code":
      return <FileCode size={14} />;
  }
}

function buildHtmlSrcDoc(html: string): string {
  const trimmed = html.trim();
  if (/^<!doctype\s+html|^<html[\s>]/i.test(trimmed)) {
    return trimmed;
  }
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<style>
  *, *::before, *::after { box-sizing: border-box; }
  body {
    margin: 0;
    padding: 20px;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    background: #ffffff;
    color: #111827;
    line-height: 1.5;
  }
</style>
</head>
<body>${trimmed}</body>
</html>`;
}

function buildSvgSrcDoc(svg: string): string {
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<style>
  html, body {
    margin: 0;
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
    background-color: #f8fafc;
    background-image:
      linear-gradient(45deg, #e2e8f0 25%, transparent 25%),
      linear-gradient(-45deg, #e2e8f0 25%, transparent 25%),
      linear-gradient(45deg, transparent 75%, #e2e8f0 75%),
      linear-gradient(-45deg, transparent 75%, #e2e8f0 75%);
    background-size: 20px 20px;
    background-position: 0 0, 0 10px, 10px -10px, -10px 0px;
    overflow: auto;
    padding: 24px;
    box-sizing: border-box;
  }
  svg {
    max-width: 100%;
    max-height: 100%;
    height: auto;
    box-shadow: 0 2px 12px rgba(0, 0, 0, 0.08);
    background: #ffffff;
    border-radius: 6px;
  }
</style>
</head>
<body>${svg}</body>
</html>`;
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

function buildMermaidSrcDoc(diagram: string): string {
  const escaped = escapeHtml(diagram);
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<style>
  html, body {
    margin: 0;
    min-height: 100%;
    background: #ffffff;
    color: #111827;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    box-sizing: border-box;
  }
  .mermaid {
    max-width: 100%;
  }
  .fallback {
    white-space: pre-wrap;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 13px;
    background: #f8fafc;
    border: 1px solid #e2e8f0;
    border-radius: 8px;
    padding: 16px;
  }
</style>
</head>
<body>
  <div class="mermaid" id="diagram">${escaped}</div>
  <script type="module">
    try {
      const { default: mermaid } = await import("https://cdn.jsdelivr.net/npm/mermaid@11/dist/mermaid.esm.min.mjs");
      mermaid.initialize({ startOnLoad: false, theme: "default", securityLevel: "strict" });
      await mermaid.run({ nodes: [document.getElementById("diagram")] });
    } catch {
      const el = document.getElementById("diagram");
      if (el) el.className = "fallback";
    }
  </script>
</body>
</html>`;
}

const ArtifactPanel = memo(function ArtifactPanel({
  artifact,
  onClose,
}: ArtifactPanelProps) {
  const supportsPreview = artifact.kind !== "code";
  const [viewMode, setViewMode] = useState<ViewMode>(
    supportsPreview ? "preview" : "code"
  );
  const [copied, setCopied] = useState(false);

  // Reset view mode when switching to a different artifact.
  useEffect(() => {
    setViewMode(artifact.kind !== "code" ? "preview" : "code");
    setCopied(false);
  }, [artifact.id, artifact.kind]);

  const handleCopy = useCallback(async () => {
    try {
      await navigator.clipboard.writeText(artifact.content);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch {
      // Clipboard unavailable.
    }
  }, [artifact.content]);

  const handleDownload = useCallback(() => {
    const ext = artifactFileExtension(artifact);
    const slug = artifact.title
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-|-$/g, "") || "artifact";
    const blob = new Blob([artifact.content], { type: "text/plain;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `${slug}.${ext}`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  }, [artifact]);

  const iframeSrcDoc = useMemo(() => {
    if (artifact.kind === "html") return buildHtmlSrcDoc(artifact.content);
    if (artifact.kind === "svg") return buildSvgSrcDoc(artifact.content);
    if (artifact.kind === "mermaid") return buildMermaidSrcDoc(artifact.content);
    return null;
  }, [artifact.kind, artifact.content]);

  const lines = useMemo(() => artifact.content.split("\n"), [artifact.content]);

  return (
    <aside className="artifact-panel" aria-label={`Artifact: ${artifact.title}`}>
      <header className="artifact-panel-header">
        <div className="artifact-panel-title-group">
          <span className="artifact-panel-icon" aria-hidden="true">
            <ArtifactKindIcon kind={artifact.kind} />
          </span>
          <div className="artifact-panel-meta">
            <strong className="artifact-panel-title" title={artifact.title}>
              {artifact.title}
            </strong>
            <span className="artifact-panel-subtitle">
              {artifactKindLabel(artifact)} · {artifact.lineCount}{" "}
              {artifact.lineCount === 1 ? "line" : "lines"}
            </span>
          </div>
        </div>

        <div className="artifact-panel-controls">
          {supportsPreview && (
            <div className="artifact-mode-toggle" role="tablist" aria-label="Artifact view">
              <button
                type="button"
                role="tab"
                aria-selected={viewMode === "preview"}
                className={`artifact-mode-btn ${viewMode === "preview" ? "is-active" : ""}`}
                onClick={() => setViewMode("preview")}
              >
                <Eye size={12} />
                <span>Preview</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={viewMode === "code"}
                className={`artifact-mode-btn ${viewMode === "code" ? "is-active" : ""}`}
                onClick={() => setViewMode("code")}
              >
                <Code2 size={12} />
                <span>Code</span>
              </button>
            </div>
          )}

          <button
            type="button"
            className="artifact-icon-btn"
            onClick={() => void handleCopy()}
            title="Copy source"
            aria-label="Copy artifact source"
          >
            {copied ? <Check size={14} /> : <Copy size={14} />}
          </button>

          <button
            type="button"
            className="artifact-icon-btn"
            onClick={handleDownload}
            title="Download file"
            aria-label="Download artifact"
          >
            <Download size={14} />
          </button>

          <button
            type="button"
            className="artifact-icon-btn"
            onClick={onClose}
            title="Close artifact"
            aria-label="Close artifact panel"
          >
            <X size={15} />
          </button>
        </div>
      </header>

      <div className="artifact-panel-body">
        {viewMode === "preview" && supportsPreview ? (
          artifact.kind === "markdown" ? (
            <div className="artifact-markdown-preview">
              <MarkdownBody content={artifact.content} />
            </div>
          ) : (
            <iframe
              key={artifact.id}
              className="artifact-preview-frame"
              title={artifact.title}
              sandbox={artifact.kind === "svg" ? "" : "allow-scripts"}
              srcDoc={iframeSrcDoc ?? ""}
            />
          )
        ) : (
          <div className="artifact-code-view">
            <pre className="artifact-code-pre">
              <code>
                {lines.map((line, i) => (
                  <div key={i} className="artifact-code-line">
                    <span className="artifact-code-ln">{i + 1}</span>
                    <span className="artifact-code-text">{line || " "}</span>
                  </div>
                ))}
              </code>
            </pre>
          </div>
        )}
      </div>
    </aside>
  );
});

export default ArtifactPanel;
