export type ArtifactKind =
  | "html"
  | "svg"
  | "mermaid"
  | "markdown"
  | "code"
  | "document";

export type ArtifactItem = {
  id: string;
  messageId: string;
  title: string;
  kind: ArtifactKind;
  language: string;
  content: string;
  lineCount: number;
  /** Absolute or workspace-relative file path for generated documents (PDF/DOCX/PPTX/XLSX). */
  filePath?: string;
};

const PREVIEWABLE_LANGS: Record<string, ArtifactKind> = {
  html: "html",
  htm: "html",
  svg: "svg",
  mermaid: "mermaid",
  markdown: "markdown",
  md: "markdown",
};

const LANGUAGE_LABELS: Record<string, string> = {
  html: "HTML Preview",
  htm: "HTML Preview",
  svg: "SVG Graphic",
  mermaid: "Mermaid Diagram",
  markdown: "Markdown Document",
  md: "Markdown Document",
  ts: "TypeScript",
  tsx: "React TSX",
  js: "JavaScript",
  jsx: "React JSX",
  py: "Python",
  python: "Python",
  rs: "Rust",
  rust: "Rust",
  css: "CSS",
  json: "JSON",
  sql: "SQL",
  sh: "Shell Script",
  bash: "Shell Script",
  yaml: "YAML",
  yml: "YAML",
  toml: "TOML",
  go: "Go",
  java: "Java",
  cpp: "C++",
  c: "C",
};

const MIN_MARKDOWN_LINES = 6;
const MIN_CODE_LINES = 10;

function inferTitle(kind: ArtifactKind, language: string, content: string): string {
  if (kind === "html") {
    const titleMatch = content.match(/<title[^>]*>([^<]+)<\/title>/i);
    if (titleMatch?.[1]?.trim()) return titleMatch[1].trim();
    const h1Match = content.match(/<h1[^>]*>([^<]+)<\/h1>/i);
    if (h1Match?.[1]?.trim()) return h1Match[1].trim();
    return "HTML Preview";
  }

  if (kind === "svg") {
    const titleMatch = content.match(/<title[^>]*>([^<]+)<\/title>/i);
    if (titleMatch?.[1]?.trim()) return titleMatch[1].trim();
    return "SVG Graphic";
  }

  if (kind === "mermaid") {
    const firstLine = content.trim().split("\n")[0]?.trim() ?? "";
    if (/^(flowchart|graph)\b/i.test(firstLine)) return "Flowchart Diagram";
    if (/^sequenceDiagram\b/i.test(firstLine)) return "Sequence Diagram";
    if (/^classDiagram\b/i.test(firstLine)) return "Class Diagram";
    if (/^erDiagram\b/i.test(firstLine)) return "ER Diagram";
    if (/^stateDiagram\b/i.test(firstLine)) return "State Diagram";
    return "Mermaid Diagram";
  }

  if (kind === "markdown") {
    const heading = content.match(/^#{1,3}\s+(.+)$/m);
    if (heading?.[1]?.trim()) return heading[1].trim();
    return "Markdown Document";
  }

  const label = LANGUAGE_LABELS[language] ?? (language ? language.toUpperCase() : "Code");
  return `${label} Artifact`;
}

export function artifactFileExtension(artifact: ArtifactItem): string {
  switch (artifact.kind) {
    case "html":
      return "html";
    case "svg":
      return "svg";
    case "mermaid":
      return "mmd";
    case "markdown":
      return "md";
    case "code":
      return artifact.language || "txt";
    case "document":
      return artifact.language || "pdf";
  }
}

export function artifactKindLabel(artifact: ArtifactItem): string {
  switch (artifact.kind) {
    case "html":
      return "HTML";
    case "svg":
      return "SVG";
    case "mermaid":
      return "Mermaid";
    case "markdown":
      return "Markdown";
    case "code":
      return LANGUAGE_LABELS[artifact.language] ?? (artifact.language.toUpperCase() || "Code");
    case "document":
      return (artifact.language || "DOC").toUpperCase();
  }
}

/**
 * Extract previewable artifacts (HTML, SVG, Mermaid, substantial Markdown, and
 * substantial code blocks) from an assistant message's markdown content.
 */
export function extractArtifacts(messageId: string, content: string): ArtifactItem[] {
  if (!content) return [];

  const artifacts: ArtifactItem[] = [];
  const fenceRegex = /```([a-zA-Z0-9_+-]*)[ \t]*\r?\n([\s\S]*?)```/g;
  let match: RegExpExecArray | null;
  let index = 0;

  while ((match = fenceRegex.exec(content)) !== null) {
    const rawLang = (match[1] ?? "").trim().toLowerCase();
    const body = (match[2] ?? "").replace(/\s+$/, "");
    if (!body.trim()) continue;

    const lineCount = body.split("\n").length;
    const mappedKind = PREVIEWABLE_LANGS[rawLang];

    let kind: ArtifactKind | null = null;
    if (mappedKind === "html" || mappedKind === "svg" || mappedKind === "mermaid") {
      kind = mappedKind;
    } else if (mappedKind === "markdown") {
      if (lineCount >= MIN_MARKDOWN_LINES || body.length >= 240) {
        kind = "markdown";
      }
    } else if (rawLang && lineCount >= MIN_CODE_LINES) {
      kind = "code";
    }

    if (!kind) continue;

    artifacts.push({
      id: `${messageId}::artifact::${index++}`,
      messageId,
      title: inferTitle(kind, rawLang, body),
      kind,
      language: rawLang || kind,
      content: body,
      lineCount,
    });
  }

  return artifacts;
}

const DOC_TOOL_NAMES = new Set(["create_document", "generate_document", "write_document"]);

/**
 * Extract generated document artifacts (PDF, DOCX, PPTX, XLSX) from an
 * assistant message's tool call traces.
 */
export function extractDocumentArtifacts(
  messageId: string,
  toolCalls?: Array<{
    name?: string;
    args?: Record<string, unknown>;
    result?: string;
    status?: string;
  }>
): ArtifactItem[] {
  if (!toolCalls || toolCalls.length === 0) return [];
  const artifacts: ArtifactItem[] = [];
  let index = 0;

  for (const call of toolCalls) {
    if (!call.name || !DOC_TOOL_NAMES.has(call.name)) continue;
    if (call.status === "error") continue;
    const rawPath =
      typeof call.args?.path === "string"
        ? call.args.path
        : typeof call.args?.file_path === "string"
          ? call.args.file_path
          : "";
    if (!rawPath) continue;
    const extMatch = rawPath.match(/\.([a-zA-Z0-9]+)$/);
    const ext = (extMatch?.[1] ?? "pdf").toLowerCase();
    if (!["pdf", "docx", "pptx", "xlsx"].includes(ext)) continue;

    const fileName = rawPath.split(/[\\/]/).pop() ?? rawPath;
    const title =
      typeof call.args?.title === "string" && call.args.title.trim()
        ? call.args.title.trim()
        : fileName;

    artifacts.push({
      id: `${messageId}::doc::${index++}`,
      messageId,
      title,
      kind: "document",
      language: ext,
      content: call.result ?? `Generated ${fileName}`,
      lineCount: 1,
      filePath: rawPath,
    });
  }

  return artifacts;
}
