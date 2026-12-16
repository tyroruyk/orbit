export type McpScope = "global" | "workspace";
export type McpSource = "orbit" | "claude";
export type McpTransport = "stdio" | "http";
export type McpConnectionStatus = "disconnected" | "connected" | "error";

export type McpToolSummary = {
  name: string;
  exposedName: string;
  description: string;
  inputSchema: Record<string, unknown>;
};

export type McpServerInfo = {
  key: string;
  name: string;
  scope: McpScope;
  source: McpSource;
  transport: McpTransport;
  command: string | null;
  args: string[];
  env: Record<string, string>;
  url: string | null;
  headers: Record<string, string>;
  configPath: string;
  enabled: boolean;
  removable: boolean;
  status: McpConnectionStatus;
  error: string | null;
  tools: McpToolSummary[];
};

export type UpsertMcpServerInput = {
  name: string;
  scope: McpScope;
  transport: McpTransport;
  command?: string | null;
  args: string[];
  env: Record<string, string>;
  url?: string | null;
  headers: Record<string, string>;
};

/** Parse whitespace-separated CLI args, supporting simple single/double quotes. */
export function parseArgsString(raw: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i];
    if (quote) {
      if (ch === quote) {
        quote = null;
      } else {
        cur += ch;
      }
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (/\s/.test(ch)) {
      if (cur.length > 0) {
        out.push(cur);
        cur = "";
      }
    } else {
      cur += ch;
    }
  }
  if (cur.length > 0) out.push(cur);
  return out;
}

/** Parse newline-separated `KEY=VALUE` (or `Header: Value`) pairs. */
export function parseKeyValueLines(raw: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    const eqIdx = trimmed.indexOf("=");
    const colonIdx = trimmed.indexOf(":");
    let splitIdx = eqIdx;
    if (splitIdx === -1 || (colonIdx !== -1 && colonIdx < splitIdx)) {
      splitIdx = colonIdx;
    }
    if (splitIdx <= 0) continue;
    const key = trimmed.slice(0, splitIdx).trim();
    const val = trimmed.slice(splitIdx + 1).trim();
    if (key) out[key] = val;
  }
  return out;
}
