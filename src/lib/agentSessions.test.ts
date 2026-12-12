import assert from "node:assert/strict";
import { test } from "node:test";

import {
  appendStreamedText,
  buildRequestMessages,
  collectSubagentGroups,
  deriveTitle,
  dropTurn,
  formatDuration,
  groupSessionsByDate,
  groupToolTraces,
  isGraphTool,
  mergeReloadedTranscript,
  nextMessageId,
  parseSessionTimestamp,
  retryPrompt,
  sessionDayLabel,
  shortenPath,
  storedMessageId,
  streamingStatusLabel,
  toolLabel,
  turnStartIndex,
  upsertToolTraces,
  workspaceLabel,
  type AgentToolTrace,
  type AgentTranscriptMessage,
} from "./agentSessions.ts";

function trace(
  id: string,
  name: string,
  overrides: Partial<AgentToolTrace> = {}
): AgentToolTrace {
  return {
    id,
    name,
    arguments: {},
    summary: `${name} ${id}`,
    status: "running",
    ...overrides,
  };
}

test("toolLabel maps known tools to friendly labels", () => {
  assert.equal(toolLabel("read_file"), "Read file");
  assert.equal(toolLabel("query_graph"), "Query graph");
});

test("toolLabel falls back to the raw name for unknown tools", () => {
  assert.equal(toolLabel("mystery_tool"), "mystery_tool");
});

test("isGraphTool distinguishes graph tools from filesystem tools", () => {
  assert.equal(isGraphTool("explain_symbol"), true);
  assert.equal(isGraphTool("find_path"), true);
  assert.equal(isGraphTool("read_file"), false);
  assert.equal(isGraphTool("search_code"), false);
});

test("formatDuration renders sub-second and second durations", () => {
  assert.equal(formatDuration(12), "12 ms");
  assert.equal(formatDuration(1500), "1.5 s");
});

test("formatDuration returns an empty string when unknown", () => {
  assert.equal(formatDuration(null), "");
  assert.equal(formatDuration(undefined), "");
});

test("upsertToolTraces appends unseen ids", () => {
  const merged = upsertToolTraces([trace("a", "read_file")], [
    trace("b", "search_code"),
  ]);
  assert.equal(merged.length, 2);
  assert.equal(merged[1].id, "b");
});

test("upsertToolTraces replaces an existing id rather than duplicating it", () => {
  const merged = upsertToolTraces(
    [trace("a", "read_file", { status: "running" })],
    [trace("a", "read_file", { status: "completed", result: "ok" })]
  );
  assert.equal(merged.length, 1);
  assert.equal(merged[0].status, "completed");
  assert.equal(merged[0].result, "ok");
});

test("upsertToolTraces leaves the list untouched when nothing arrives", () => {
  const existing = [trace("a", "read_file")];
  assert.equal(upsertToolTraces(existing, []), existing);
});

test("groupToolTraces collapses consecutive runs of the same tool", () => {
  const groups = groupToolTraces([
    trace("a", "read_file"),
    trace("b", "read_file"),
    trace("c", "search_code"),
  ]);
  assert.equal(groups.length, 2);
  assert.equal(groups[0].traces.length, 2);
  assert.equal(groups[1].traces.length, 1);
});

test("groupToolTraces keeps repeated tools apart when not consecutive", () => {
  const groups = groupToolTraces([
    trace("a", "read_file"),
    trace("b", "search_code"),
    trace("c", "read_file"),
  ]);
  assert.equal(groups.length, 3);
});

test("buildRequestMessages keeps only user and assistant turns", () => {
  const messages = buildRequestMessages([
    { role: "user", content: "hello" },
    { role: "assistant", content: "hi", toolCalls: [] },
    { role: "system", content: "ignored" },
  ]);
  assert.equal(messages.length, 2);
  assert.deepEqual(messages[0], { role: "user", content: "hello" });
});

test("buildRequestMessages drops empty turns", () => {
  const messages = buildRequestMessages([
    { role: "user", content: "   " },
    { role: "assistant", content: "answer" },
  ]);
  assert.equal(messages.length, 1);
  assert.equal(messages[0].role, "assistant");
});

test("deriveTitle truncates long messages with an ellipsis", () => {
  const title = deriveTitle("a".repeat(80));
  assert.equal(title.length, 61);
  assert.ok(title.endsWith("…"));
});

test("deriveTitle collapses newlines into spaces", () => {
  assert.equal(deriveTitle("first\nsecond"), "first second");
});

test("deriveTitle falls back for blank input", () => {
  assert.equal(deriveTitle("   "), "New session");
});

test("workspaceLabel uses the last path segment", () => {
  assert.equal(workspaceLabel("/Users/me/code/orbit"), "orbit");
  assert.equal(workspaceLabel("/Users/me/code/orbit/"), "orbit");
});

test("workspaceLabel handles Windows-style separators", () => {
  assert.equal(workspaceLabel("C:\\dev\\orbit"), "orbit");
});

test("workspaceLabel returns an empty string for a blank path", () => {
  assert.equal(workspaceLabel("  "), "");
});

test("shortenPath keeps a short path whole", () => {
  assert.equal(shortenPath("/Users/me/orbit", 34), "/Users/me/orbit");
});

test("shortenPath keeps the tail of a long path", () => {
  const result = shortenPath(
    "/Users/avishekdutta/Documents/Engineering/orbit",
    34
  );
  assert.ok(result.startsWith("…/"), result);
  assert.ok(result.endsWith("orbit"), result);
  assert.ok(result.length <= 34, result);
});

test("shortenPath never loses the last segment", () => {
  const result = shortenPath(
    "/Users/avishekdutta/Documents/Engineering/orbit",
    12
  );
  assert.ok(result.endsWith("orbit"), result);
});

test("shortenPath does not mangle the separators", () => {
  // The old CSS used `direction: rtl`, which reordered the path and dropped
  // the root slash. The path must survive exactly.
  const result = shortenPath("/Users/me/code/orbit", 20);
  assert.ok(result.includes("code/orbit"), result);
  assert.ok(!result.includes("//"), result);
});

test("shortenPath handles Windows-style separators", () => {
  const result = shortenPath("C:\\dev\\orbit\\packages", 16);
  assert.ok(result.endsWith("packages"), result);
});

function message(
  id: string,
  overrides: Partial<AgentTranscriptMessage> = {}
): AgentTranscriptMessage {
  return {
    id,
    role: "assistant",
    content: "",
    ...overrides,
  };
}

test("mergeReloadedTranscript drops an in-flight message the store already has", () => {
  // The user turn is written to the database and still held locally, so a
  // reload that lands in that window sees it twice.
  const stored = [message("stored_1", { role: "user", content: "Hello" })];
  const inFlight = [message("user_1", { role: "user", content: "Hello" })];

  const merged = mergeReloadedTranscript(stored, inFlight);
  assert.equal(merged.length, 1);
  assert.equal(merged[0].id, "stored_1");
});

test("mergeReloadedTranscript keeps an in-flight message the store lacks", () => {
  const stored = [message("stored_1", { role: "user", content: "Hello" })];
  const inFlight = [message("assistant_1", { role: "assistant", content: "Hi" })];

  const merged = mergeReloadedTranscript(stored, inFlight);
  assert.equal(merged.length, 2);
  assert.equal(merged[1].id, "assistant_1");
});

test("turnStartIndex finds the user message that started the turn", () => {
  const messages = [
    message("user_1", { role: "user", content: "First" }),
    message("assistant_1", { role: "assistant", content: "Answer" }),
    message("user_2", { role: "user", content: "Second" }),
    message("assistant_2", { role: "assistant", content: "Broken" }),
  ];

  assert.equal(turnStartIndex(messages, 3), 2);
});

test("turnStartIndex has no turn when there is no preceding user message", () => {
  const messages = [message("assistant_1", { role: "assistant", content: "Hi" })];

  assert.equal(turnStartIndex(messages, 0), null);
});

test("turnStartIndex ignores an out-of-range index", () => {
  assert.equal(turnStartIndex([], 0), null);
});

test("retryPrompt is the question the failed turn asked", () => {
  const messages = [
    message("user_1", { role: "user", content: "Read a.txt" }),
    message("assistant_1", { role: "assistant", content: "" }),
  ];

  assert.equal(retryPrompt(messages, 1), "Read a.txt");
});

test("retryPrompt has nothing to send when the question is empty", () => {
  const messages = [
    message("user_1", { role: "user", content: "   " }),
    message("assistant_1", { role: "assistant", content: "" }),
  ];

  assert.equal(retryPrompt(messages, 1), null);
});

test("dropTurn removes the failed turn and keeps the earlier conversation", () => {
  const messages = [
    message("user_1", { role: "user", content: "First" }),
    message("assistant_1", { role: "assistant", content: "Answer" }),
    message("user_2", { role: "user", content: "Second" }),
    message("assistant_2", { role: "assistant", content: "Broken" }),
  ];

  const dropped = dropTurn(messages, 3);
  assert.equal(dropped.length, 2);
  assert.equal(dropped[0].id, "user_1");
  assert.equal(dropped[1].id, "assistant_1");
});

test("dropTurn leaves the transcript alone when there is no turn to drop", () => {
  const messages = [message("assistant_1", { role: "assistant", content: "Hi" })];

  assert.equal(dropTurn(messages, 0), messages);
});

test("storedMessageId reads the database id of a stored message", () => {
  assert.equal(storedMessageId("stored_42"), 42);
});

test("storedMessageId has nothing for a message that was never stored", () => {
  // A message still being streamed has no stored copy to delete.
  assert.equal(storedMessageId("assistant_1"), null);
});

test("mergeReloadedTranscript keeps messages that differ in role", () => {
  // Same text, different roles: two distinct messages, not a duplicate.
  const stored = [message("stored_1", { role: "user", content: "Hi" })];
  const inFlight = [message("assistant_1", { role: "assistant", content: "Hi" })];

  const merged = mergeReloadedTranscript(stored, inFlight);
  assert.equal(merged.length, 2);
});

test("mergeReloadedTranscript keeps messages that differ in content", () => {
  const stored = [message("stored_1", { role: "user", content: "Hello" })];
  const inFlight = [message("user_1", { role: "user", content: "Goodbye" })];

  const merged = mergeReloadedTranscript(stored, inFlight);
  assert.equal(merged.length, 2);
});

test("mergeReloadedTranscript shows the first message of a new session once", () => {
  // The reported bug: sending a message without clicking "New session"
  // creates the session, which triggers a transcript reload, and the user
  // turn showed up twice — once from the reload, once from the local copy.
  const text = "Explain this repo";
  const stored = [
    message("stored_1", { role: "user", content: text, persisted: true }),
  ];
  const local = [
    message("user_1", { role: "user", content: text }),
    message("assistant_1", { role: "assistant", content: "" }),
  ];

  const merged = mergeReloadedTranscript(stored, local);
  const userTurns = merged.filter(
    (item) => item.role === "user" && item.content === text
  );
  assert.equal(userTurns.length, 1);
});

test("appendStreamedText appends content to the matching message", () => {
  const next = appendStreamedText(
    [message("a", { content: "Hello" }), message("b")],
    "b",
    " world",
    "",
    []
  );
  assert.equal(next[1].content, " world");
  assert.equal(next[0].content, "Hello");
});

test("appendStreamedText appends thinking independently of content", () => {
  const next = appendStreamedText(
    [message("a", { thinking: "step 1" })],
    "a",
    "",
    " step 2",
    []
  );
  assert.equal(next[0].thinking, "step 1 step 2");
  assert.equal(next[0].content, "");
});

test("appendStreamedText merges tool traces into the target message", () => {
  const next = appendStreamedText(
    [message("a", { toolCalls: [] })],
    "a",
    "",
    "",
    [trace("t1", "read_file", { status: "completed" })]
  );
  assert.equal(next[0].toolCalls?.length, 1);
  assert.equal(next[0].toolCalls?.[0].status, "completed");
});

test("appendStreamedText leaves other messages untouched", () => {
  const other = message("b", { content: "keep me" });
  const next = appendStreamedText(
    [message("a"), other],
    "a",
    "text",
    "",
    []
  );
  assert.equal(next[1], other);
  assert.equal(next[1].content, "keep me");
});

test("appendStreamedText returns the same list when the target is gone", () => {
  const messages = [message("a")];
  const next = appendStreamedText(messages, "missing", "text", "", []);
  assert.equal(next, messages);
});

test("nextMessageId returns unique ids", () => {
  const first = nextMessageId("assistant");
  const second = nextMessageId("assistant");
  assert.notEqual(first, second);
  assert.ok(first.startsWith("assistant_"));
});

test("streamingStatusLabel reflects the current agent phase", () => {
  assert.equal(streamingStatusLabel(message("a"), false), null);
  assert.equal(streamingStatusLabel(message("a"), true), "Thinking…");
  assert.equal(
    streamingStatusLabel(message("a", { thinking: "checking" }), true),
    "Thinking…"
  );
  assert.equal(
    streamingStatusLabel(
      message("a", {
        toolCalls: [trace("t0", "run_command", { status: "awaiting_approval" })],
      }),
      true
    ),
    "Waiting for approval…"
  );
  assert.equal(
    streamingStatusLabel(
      message("a", { toolCalls: [trace("t1", "read_file", { status: "running" })] }),
      true
    ),
    "Running Read file…"
  );
  assert.equal(
    streamingStatusLabel(message("a", { content: "Here is" }), true),
    "Responding…"
  );
});

test("collectSubagentGroups picks out the delegations", () => {
  const groups = collectSubagentGroups([
    trace("d0", "delegate", {
      arguments: { agent: "explore" },
      result: "Found it in src/main.ts.",
      durationMs: 2400,
    }),
    trace("t0", "read_file", { result: "contents" }),
  ]);

  assert.equal(groups.length, 1);
  assert.equal(groups[0].agent, "explore");
  assert.equal(groups[0].report, "Found it in src/main.ts.");
  assert.equal(groups[0].durationMs, 2400);
});

test("collectSubagentGroups ignores ordinary tools", () => {
  const groups = collectSubagentGroups([trace("t0", "read_file")]);
  assert.equal(groups.length, 0);
});

test("collectSubagentGroups handles a running delegation", () => {
  const groups = collectSubagentGroups([
    trace("d0", "delegate", {
      arguments: { agent: "plan" },
      status: "running",
      result: null,
    }),
  ]);
  assert.equal(groups.length, 1);
  assert.equal(groups[0].agent, "plan");
  assert.equal(groups[0].report, "");
  assert.equal(groups[0].durationMs, null);
});

test("collectSubagentGroups falls back to a generic name", () => {
  const groups = collectSubagentGroups([
    trace("d0", "delegate", { arguments: {} }),
  ]);
  assert.equal(groups[0].agent, "subagent");
});

test("parseSessionTimestamp reads a SQLite timestamp as UTC", () => {
  const parsed = parseSessionTimestamp("2026-03-05 14:30:00");
  assert.ok(parsed);
  // Read as UTC, not as the machine's local time.
  assert.equal(parsed?.toISOString(), "2026-03-05T14:30:00.000Z");
});

test("parseSessionTimestamp reads a full ISO timestamp", () => {
  const parsed = parseSessionTimestamp("2026-03-05T14:30:00.000Z");
  assert.equal(parsed?.toISOString(), "2026-03-05T14:30:00.000Z");
});

test("parseSessionTimestamp rejects an empty or broken value", () => {
  assert.equal(parseSessionTimestamp(""), null);
  assert.equal(parseSessionTimestamp("   "), null);
  assert.equal(parseSessionTimestamp("not a date"), null);
});

test("sessionDayLabel names today and yesterday", () => {
  const now = new Date("2026-03-05T12:00:00Z");
  assert.equal(
    sessionDayLabel(new Date("2026-03-05T01:00:00Z"), now),
    "Today"
  );
  assert.equal(
    sessionDayLabel(new Date("2026-03-04T23:59:00Z"), now),
    "Yesterday"
  );
});

test("sessionDayLabel gives an older day its date", () => {
  const now = new Date("2026-03-05T12:00:00Z");
  const label = sessionDayLabel(new Date("2026-01-02T10:00:00Z"), now);
  assert.notEqual(label, "Today");
  assert.notEqual(label, "Yesterday");
  assert.match(label, /Jan/);
  // A day in the same year does not carry the year.
  assert.doesNotMatch(label, /2026/);
});

test("sessionDayLabel carries the year for a day in another year", () => {
  const now = new Date("2026-03-05T12:00:00Z");
  const label = sessionDayLabel(new Date("2024-01-02T10:00:00Z"), now);
  assert.match(label, /2024/);
});

test("groupSessionsByDate groups by day and keeps the order", () => {
  const now = new Date("2026-03-05T12:00:00Z");
  const groups = groupSessionsByDate(
    [
      { id: "a", title: "A", updatedAt: "2026-03-05 09:00:00" },
      { id: "b", title: "B", updatedAt: "2026-03-05 08:00:00" },
      { id: "c", title: "C", updatedAt: "2026-03-03 08:00:00" },
    ],
    now
  );

  assert.equal(groups.length, 2);
  assert.equal(groups[0].label, "Today");
  assert.deepEqual(
    groups[0].sessions.map((s) => s.id),
    ["a", "b"]
  );
  assert.equal(groups[1].sessions.length, 1);
  assert.equal(groups[1].sessions[0].id, "c");
});

test("groupSessionsByDate keeps a session with no timestamp reachable", () => {
  const groups = groupSessionsByDate(
    [{ id: "a", title: "A", updatedAt: "" }],
    new Date("2026-03-05T12:00:00Z")
  );
  assert.equal(groups.length, 1);
  assert.equal(groups[0].label, "Older");
  assert.equal(groups[0].sessions[0].id, "a");
});

test("groupSessionsByDate returns nothing for an empty list", () => {
  assert.deepEqual(groupSessionsByDate([]), []);
});
