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
  const name = slashCommandName(text);
  if (!name || isBuiltinCommandName(name)) return false;
  return skills.some((skill) => skill.enabled && skill.name === name);
}
