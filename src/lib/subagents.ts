/**
 * Pure helpers for subagent definitions and delegation display.
 *
 * Free of React and Tauri imports so it can be unit tested with the plain
 * `node --test` runner the project already uses.
 */

/** The frontmatter of a subagent definition. */
export type AgentFrontmatter = {
  name: string | null;
  description: string | null;
  tools: string[];
  model: string | null;
  maxTurns: number | null;
};

/** A subagent the main agent may delegate to. */
export type AgentDefinition = {
  name: string;
  description: string;
  tools: string[];
  maxTurns: number;
};

/** The outcome of one delegated run. */
export type AgentRunSummary = {
  /** The name of the subagent that ran. */
  agent: string;
  /** How many tool calls it made. */
  steps: number;
  /** How long it took, in milliseconds. */
  durationMs: number;
  /** Its final report. */
  report: string;
};

/**
 * Parse the frontmatter of a definition file.
 *
 * The format is the small YAML subset the subagent format needs: `key: value`
 * pairs and `key: [a, b]` lists. Returns empty frontmatter when the file has
 * none.
 */
export function parseAgentFrontmatter(text: string): AgentFrontmatter {
  const empty: AgentFrontmatter = {
    name: null,
    description: null,
    tools: [],
    model: null,
    maxTurns: null,
  };

  const trimmed = text.replace(/^\uFEFF/, "").trimStart();
  if (!trimmed.startsWith("---")) return empty;

  const end = trimmed.indexOf("\n---", 3);
  if (end === -1) return empty;

  const block = trimmed.slice(3, end);
  const frontmatter: AgentFrontmatter = { ...empty };

  for (const rawLine of block.split("\n")) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;

    const separator = line.indexOf(":");
    if (separator === -1) continue;

    const key = line.slice(0, separator).trim().toLowerCase();
    const value = line.slice(separator + 1).trim();

    switch (key) {
      case "name":
        frontmatter.name = unquote(value) || null;
        break;
      case "description":
        frontmatter.description = unquote(value) || null;
        break;
      case "model":
        frontmatter.model = unquote(value) || null;
        break;
      case "max_turns":
      case "maxturns": {
        const turns = Number.parseInt(value, 10);
        frontmatter.maxTurns = Number.isFinite(turns) ? turns : null;
        break;
      }
      case "tools":
        frontmatter.tools = parseList(value);
        break;
      default:
        break;
    }
  }

  return frontmatter;
}

/**
 * Build a definition from a file's contents.
 *
 * Returns null when the frontmatter is missing a name or a description, since
 * the model cannot call an agent it cannot name or place.
 */
export function parseAgentDefinition(text: string): AgentDefinition | null {
  const frontmatter = parseAgentFrontmatter(text);
  if (!frontmatter.name || !frontmatter.description) return null;

  return {
    name: frontmatter.name,
    description: frontmatter.description,
    tools: frontmatter.tools,
    maxTurns: frontmatter.maxTurns ?? 8,
  };
}

/**
 * The tools a definition allows.
 *
 * `delegate` is never allowed: a subagent that could delegate could recurse
 * without bound.
 *
 * An empty list means no tools. The safe reading of "no tool list" is "this
 * agent only talks", not "this agent may do anything".
 */
export function agentToolAllowlist(definition: AgentDefinition): string[] {
  return definition.tools.filter((tool) => tool !== "delegate");
}

/**
 * A one-line summary of a delegated run, for the collapsed header.
 *
 * Reads as "Explore agent · 6 steps · 2.4 s".
 */
export function summarizeAgentRun(run: AgentRunSummary): string {
  const parts = [`${run.agent} agent`];

  if (run.steps > 0) {
    parts.push(`${run.steps} step${run.steps === 1 ? "" : "s"}`);
  }
  parts.push(formatSeconds(run.durationMs));

  return parts.join(" · ");
}

/**
 * Format a duration in seconds, with one decimal place.
 *
 * A subagent run is usually a few seconds, so milliseconds would be unreadable
 * and whole seconds would lose too much precision.
 */
export function formatSeconds(milliseconds: number): string {
  const seconds = milliseconds / 1000;
  return `${seconds.toFixed(1)} s`;
}

/** Strip surrounding quotes from a frontmatter value. */
function unquote(value: string): string {
  const trimmed = value.trim();
  if (trimmed.length >= 2) {
    const first = trimmed[0];
    if ((first === '"' || first === "'") && trimmed.endsWith(first)) {
      return trimmed.slice(1, -1);
    }
  }
  return trimmed;
}

/** Parse a `key: value` list into its items. */
function parseList(value: string): string[] {
  const inner = value
    .trim()
    .replace(/^\[/, "")
    .replace(/\]$/, "")
    .trim();

  if (!inner) return [];

  return inner
    .split(",")
    .map((item) => unquote(item))
    .filter((item) => item.length > 0);
}
