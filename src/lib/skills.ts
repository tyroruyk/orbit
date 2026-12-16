import type { SlashCommandDef } from "./slashCommands.ts";
import { isBuiltinCommandName, slashCommandName } from "./slashCommands.ts";
import type { SkillInfo } from "./types.ts";

/**
 * Installed skills as `/` suggestions.
 *
 * Only enabled skills are offered: `match_slash_skill` on the Rust side
 * requires `enabled`, so a disabled skill typed by hand silently does nothing
 * and should not be advertised.
 */
export function skillSlashCommands(skills: SkillInfo[]): SlashCommandDef[] {
  return skills
    .filter((skill) => skill.enabled && !isBuiltinCommandName(skill.name))
    .map((skill) => ({
      name: skill.name,
      usage: `/${skill.name}`,
      description: skill.description,
      kind: "skill" as const,
    }));
}

/**
 * Whether a message is an explicit `/<skill-name>` invocation.
 *
 * A skill whose name collides with a built-in (`help`, `clear`, `diff`, …) is
 * not treated as an invocation: `validate_skill_name` does not exclude those
 * names, but the built-in has to keep winning or `/help` would stop working.
 */
export function isSkillInvocation(
  text: string,
  skills: SkillInfo[]
): boolean {
  return parseSkillInvocation(text, skills) !== null;
}

/**
 * Parse a leading `/<skill-name> [task]` invocation if it matches an enabled,
 * non-builtin skill. Returns the skill name and remaining task text, or null.
 */
export function parseSkillInvocation(
  text: string,
  skills: SkillInfo[]
): { skillName: string; task: string } | null {
  const trimmed = text.trimStart();
  const name = slashCommandName(trimmed);
  if (!name || isBuiltinCommandName(name)) return null;
  if (!skills.some((skill) => skill.enabled && skill.name === name)) {
    return null;
  }
  const rest = trimmed.slice(name.length + 1).trimStart();
  return { skillName: name, task: rest };
}

export const SKILLS_CHANGED_EVENT = "orbit:skills-changed";

export function notifySkillsChanged(): void {
  window.dispatchEvent(new CustomEvent(SKILLS_CHANGED_EVENT));
}
