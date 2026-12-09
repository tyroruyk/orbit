type DiffViewProps = {
  diff: string;
};

function classifyDiffLine(line: string): string {
  if (line.startsWith("+++") || line.startsWith("---")) {
    return "agent-diff-line agent-diff-meta";
  }
  if (line.startsWith("@@")) {
    return "agent-diff-line agent-diff-hunk";
  }
  if (line.startsWith("+")) {
    return "agent-diff-line agent-diff-add";
  }
  if (line.startsWith("-")) {
    return "agent-diff-line agent-diff-del";
  }
  return "agent-diff-line";
}

/**
 * Renders a unified diff with line-level color coding for additions,
 * removals, and hunk headers.
 */
export default function DiffView({ diff }: DiffViewProps) {
  const lines = diff.split("\n");

  return (
    <pre className="agent-approval-diff">
      {lines.map((line, index) => (
        <span key={index} className={classifyDiffLine(line)}>
          {line}
          {index < lines.length - 1 ? "\n" : ""}
        </span>
      ))}
    </pre>
  );
}
