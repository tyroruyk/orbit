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

export function filterSlashCommands(
  query: string,
  extra: SlashCommandDef[] = []
): SlashCommandDef[] {
  const trimmed = query.trim();
  if (!trimmed.startsWith("/") || trimmed.includes(" ")) return [];
  const needle = trimmed.slice(1).toLowerCase();
  return [...SLASH_COMMANDS, ...extra].filter((c) =>
    c.name.startsWith(needle)
  );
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
