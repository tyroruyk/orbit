import type { HarnessProfile } from "./types";
import type { ThinkingLevel, ThinkingPolicy } from "./thinking";

export type SlashCommandDef = {
  name: string;
  usage: string;
  description: string;
  /** Built-ins are handled in the composer; skills are sent to the model. */
  kind?: "builtin" | "skill";
};

export const SLASH_COMMANDS: SlashCommandDef[] = [
  {
    name: "profile",
    usage: "/profile <auto|hybrid|freehand|guided>",
    description: "Switch the active Harness execution profile",
  },
  {
    name: "think",
    usage: "/think <auto|off|low|medium|high>",
    description: "Set how much reasoning the agent asks for",
  },
  {
    name: "probe",
    usage: "/probe <task>",
    description: "Run Propose-Probe-Compose across candidate approaches",
  },
  {
    name: "compact",
    usage: "/compact",
    description: "Ask the Harness to compact older context and pin key facts",
  },
  {
    name: "playbook",
    usage: "/playbook",
    description: "Open the Evolving Workspace Playbook in the Inspector",
  },
  {
    name: "permissions",
    usage: "/permissions",
    description: "Open workspace permission rules & command mode",
  },
  {
    name: "diff",
    usage: "/diff",
    description: "Open the Changes / Diffs tab in the Inspector",
  },
  {
    name: "clear",
    usage: "/clear",
    description: "Start a fresh session in the current workspace",
  },
  {
    name: "help",
    usage: "/help",
    description: "Show available Harness slash commands",
  },
];

const CHAT_BUILTIN_NAMES = new Set(["think", "clear", "help"]);

/** Built-in slash commands that apply in Chat mode. */
export const CHAT_SLASH_COMMANDS: SlashCommandDef[] = SLASH_COMMANDS.filter(
  (c) => CHAT_BUILTIN_NAMES.has(c.name)
);

export type ParsedSlashCommand =
  | { kind: "profile"; profile: HarnessProfile }
  | { kind: "think"; policy: ThinkingPolicy }
  | { kind: "probe"; task: string }
  | { kind: "compact" }
  | { kind: "playbook" }
  | { kind: "permissions" }
  | { kind: "diff" }
  | { kind: "clear" }
  | { kind: "help" }
  | { kind: "error"; message: string };

const THINKING_LEVELS: ThinkingLevel[] = ["off", "low", "medium", "high"];

export function parseSlashCommand(input: string): ParsedSlashCommand | null {
  const trimmed = input.trim();
  if (!trimmed.startsWith("/")) return null;

  const [rawCmd, ...rest] = trimmed.slice(1).split(/\s+/);
  const cmd = (rawCmd ?? "").toLowerCase();
  const arg = rest.join(" ").trim();

  switch (cmd) {
    case "profile": {
      const normalized = arg.toLowerCase();
      if (normalized === "auto") return { kind: "profile", profile: "auto" };
      if (normalized === "hybrid") return { kind: "profile", profile: "hybrid" };
      if (normalized === "freehand" || normalized === "free") {
        return { kind: "profile", profile: "freeHand" };
      }
      if (normalized === "guided") return { kind: "profile", profile: "guided" };
      return {
        kind: "error",
        message: "Usage: /profile <auto|hybrid|freehand|guided>",
      };
    }
    case "think": {
      const normalized = arg.toLowerCase();
      if (normalized === "auto") {
        return { kind: "think", policy: { kind: "auto" } };
      }
      const level = THINKING_LEVELS.find((candidate) => candidate === normalized);
      if (!level) {
        return {
          kind: "error",
          message: "Usage: /think <auto|off|low|medium|high>",
        };
      }
      return { kind: "think", policy: { kind: "fixed", level } };
    }
    case "probe":
      if (!arg) {
        return { kind: "error", message: "Usage: /probe <task description>" };
      }
      return { kind: "probe", task: arg };
    case "compact":
      return { kind: "compact" };
    case "playbook":
      return { kind: "playbook" };
    case "permissions":
      return { kind: "permissions" };
    case "diff":
      return { kind: "diff" };
    case "clear":
    case "new":
      return { kind: "clear" };
    case "help":
      return { kind: "help" };
    default:
      return {
        kind: "error",
        message: `Unknown command "/${cmd}". Type /help to see available commands.`,
      };
  }
}

export type SlashTrigger = {
  /** Index of the `/` character in the input string. */
  start: number;
  /** Index immediately after the typed token (usually the caret). */
  end: number;
  /** Lowercased query after `/` (without the `/`). */
  query: string;
  /** True when `/` is the first non-whitespace token in the input. */
  atStart: boolean;
};

/**
 * Find an active `/command` autocomplete trigger immediately before `cursor`.
 *
 * Matches `/` at the start of the input or after whitespace (never inside file
 * paths like `src/lib` or URLs like `https://...`), so users can invoke `/`
 * anywhere in the prompt.
 */
export function findSlashTrigger(
  input: string,
  cursor: number = input.length
): SlashTrigger | null {
  const safeCursor = Math.max(0, Math.min(cursor, input.length));
  const before = input.slice(0, safeCursor);
  const match = before.match(/(?:^|\s)\/([^\s/]*)$/);
  if (!match) return null;
  const query = match[1].toLowerCase();
  const start = before.length - match[1].length - 1;
  const atStart = input.slice(0, start).trim().length === 0;
  return { start, end: safeCursor, query, atStart };
}

/**
 * Remove a matched `/query` trigger from `input`, collapsing redundant spaces
 * around the removal point and returning the updated text + cursor offset.
 */
export function removeSlashTrigger(
  input: string,
  trigger: SlashTrigger
): { text: string; cursor: number } {
  const before = input.slice(0, trigger.start);
  const after = input.slice(trigger.end);

  if (before.length === 0) {
    const trimmedAfter = after.replace(/^\s+/, "");
    return { text: trimmedAfter, cursor: 0 };
  }
  if (/\s$/.test(before) && /^\s/.test(after)) {
    const trimmedAfter = after.replace(/^\s+/, "");
    return { text: before + trimmedAfter, cursor: before.length };
  }
  return { text: before + after, cursor: before.length };
}

export function filterSlashCommands(
  query: string,
  extra: SlashCommandDef[] = [],
  builtins: SlashCommandDef[] = SLASH_COMMANDS
): SlashCommandDef[] {
  const trigger = findSlashTrigger(query);
  if (!trigger) return [];
  const pool = trigger.atStart ? [...builtins, ...extra] : extra;
  return pool.filter((c) => c.name.startsWith(trigger.query));
}

/** The command name a `/`-prefixed message names, lowercased, or null. */
export function slashCommandName(input: string): string | null {
  const trimmed = input.trim();
  if (!trimmed.startsWith("/")) return null;
  const [raw] = trimmed.slice(1).split(/\s+/);
  const name = (raw ?? "").toLowerCase();
  return name || null;
}

/** Whether a name is one of the built-in commands, which always win a tie. */
export function isBuiltinCommandName(name: string): boolean {
  return SLASH_COMMANDS.some((c) => c.name === name);
}
