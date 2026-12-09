/**
 * Pure helpers for the permission rule editor.
 *
 * The rule syntax is borrowed from Claude Code so a rule set can be copied
 * between the two tools unchanged.
 */

/** The three rule buckets. */
export type PermissionSet = {
  allow: string[];
  ask: string[];
  deny: string[];
};

/** Which bucket a rule belongs to. */
export type RuleBucket = keyof PermissionSet;

/** An empty rule set. */
export function emptyPermissions(): PermissionSet {
  return { allow: [], ask: [], deny: [] };
}

/**
 * Parse a block of rules, one per line.
 *
 * Blank lines and `#` comments are ignored, and surrounding whitespace is
 * trimmed.
 */
export function parseRules(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith("#"));
}

/**
 * Render a bucket of rules as text, one per line.
 */
export function formatRules(rules: string[]): string {
  return rules.join("\n");
}

/**
 * Parse a full rule set from three blocks of text.
 */
export function parsePermissionSet(
  allow: string,
  ask: string,
  deny: string
): PermissionSet {
  return {
    allow: parseRules(allow),
    ask: parseRules(ask),
    deny: parseRules(deny),
  };
}

/**
 * A parsed rule: the tool it names and its optional specifier.
 */
export type ParsedRule = {
  tool: string;
  specifier: string | null;
};

/**
 * Split a rule into its tool and specifier.
 *
 * `Bash(npm run *)` becomes `{ tool: "Bash", specifier: "npm run *" }`, and a
 * bare `Bash` becomes `{ tool: "Bash", specifier: null }`.
 *
 * A rule with no tool name is rejected: it must not degrade into a rule that
 * matches everything.
 *
 * An unbalanced parenthesis is rejected for the same reason. `Bash(rm` would
 * otherwise become a rule about a tool named `Bash(rm`, which matches
 * nothing — so the user would believe `rm` was denied when it was not. The
 * backend rejects these too, so the editor and the engine agree.
 */
export function parseRule(rule: string): ParsedRule | null {
  const trimmed = rule.trim();
  if (trimmed.length === 0) return null;

  const open = trimmed.indexOf("(");
  const close = trimmed.indexOf(")");

  // The parentheses have to balance.
  if ((open !== -1 && close === -1) || (open === -1 && close !== -1)) {
    return null;
  }

  if (open !== -1 && close > open) {
    const tool = trimmed.slice(0, open).trim();
    const specifier = trimmed.slice(open + 1, close).trim();
    if (tool.length === 0) return null;
    return { tool, specifier: specifier.length > 0 ? specifier : null };
  }

  return { tool: trimmed, specifier: null };
}

/**
 * A human-readable description of what a rule does.
 *
 * The wording is chosen to make the bucket's effect obvious: a deny rule is a
 * wall, an allow rule is a shortcut, and an ask rule is a checkpoint.
 */
export function describeRule(rule: string, bucket: RuleBucket): string {
  const parsed = parseRule(rule);
  if (!parsed) return "Invalid rule";

  if (!parsed.specifier) {
    switch (bucket) {
      case "allow":
        return `Every use of ${parsed.tool} runs without asking`;
      case "ask":
        return `Every use of ${parsed.tool} asks first`;
      case "deny":
        return `${parsed.tool} is never allowed`;
    }
  }

  switch (bucket) {
    case "allow":
      return `${parsed.tool} matching “${parsed.specifier}” runs without asking`;
    case "ask":
      return `${parsed.tool} matching “${parsed.specifier}” asks first`;
    case "deny":
      return `${parsed.tool} matching “${parsed.specifier}” is never allowed`;
  }
}

/**
 * The total number of rules across every bucket.
 */
export function countRules(permissions: PermissionSet): number {
  return (
    permissions.allow.length + permissions.ask.length + permissions.deny.length
  );
}

/**
 * A short summary of a rule set for the toolbar.
 */
export function permissionSummary(permissions: PermissionSet): string {
  const total = countRules(permissions);
  if (total === 0) return "No rules";
  const parts: string[] = [];
  if (permissions.deny.length > 0) parts.push(`${permissions.deny.length} deny`);
  if (permissions.ask.length > 0) parts.push(`${permissions.ask.length} ask`);
  if (permissions.allow.length > 0) parts.push(`${permissions.allow.length} allow`);
  return parts.join(" · ");
}
