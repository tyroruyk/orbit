export type ArtifactKind = "html" | "svg" | "mermaid" | "markdown" | "code";

export type ArtifactItem = {
  id: string;
  messageId: string;
  title: string;
  kind: ArtifactKind;
  language: string;
  content: string;
  lineCount: number;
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
