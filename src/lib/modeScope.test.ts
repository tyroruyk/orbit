import assert from "node:assert/strict";
import { test } from "node:test";

import {
  filterSessionsForScope,
  isWorkspaceVisibleInMode,
  normalizeWorkspace,
  reconcileModeWorkspaceScope,
  resolveInitialChatScope,
  sessionBelongsToScope,
  sessionMatchesMode,
  sessionTargetMode,
} from "./modeScope.ts";
import type { AgentSession, AppMode } from "./types.ts";

function session(
  id: string,
  overrides: Partial<AgentSession> = {}
): AgentSession {
  return {
    id,
    title: id,
    workspace: "/ws",
    model: "model",
    mode: "code",
    archived: false,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
    ...overrides,
  };
}

test("normalizeWorkspace trims and treats a missing path as no folder", () => {
  assert.equal(normalizeWorkspace("  /ws  "), "/ws");
  assert.equal(normalizeWorkspace("/ws"), "/ws");
  assert.equal(normalizeWorkspace(""), "");
  assert.equal(normalizeWorkspace(undefined), "");
  assert.equal(normalizeWorkspace(null), "");
});

test("sessionMatchesMode uses the session's own mode", () => {
  const chat = session("c1", { mode: "chat" });
  assert.equal(sessionMatchesMode(chat, "chat"), true);
  assert.equal(sessionMatchesMode(chat, "code"), false);
});

test("sessionMatchesMode treats a session with no mode as a code session", () => {
  const legacy = session("c1");
  delete legacy.mode;
  assert.equal(sessionMatchesMode(legacy, "code"), true);
  assert.equal(sessionMatchesMode(legacy, "chat"), false);
});

test("sessionBelongsToScope keeps a chat session with a folder out of the code list", () => {
  const chat = session("c1", { mode: "chat", workspace: "/ws" });
  assert.equal(sessionBelongsToScope(chat, "code", "/ws"), false);
});

test("sessionBelongsToScope keeps a code session with a folder out of the chat list", () => {
  // The same folder in both modes must not cross the lists.
  const code = session("k1", { mode: "code", workspace: "/ws" });
  assert.equal(sessionBelongsToScope(code, "chat", "/ws"), false);
});

test("sessionBelongsToScope matches a chat session against the folder it was created in", () => {
  const chat = session("c1", { mode: "chat", workspace: "/ws" });
  assert.equal(sessionBelongsToScope(chat, "chat", "/ws"), true);
  assert.equal(sessionBelongsToScope(chat, "chat", "/other"), false);
});

test("sessionBelongsToScope keeps a chat with no folder out of the folders", () => {
  // A chat that is not filed under a folder belongs to the "no folder" scope
  // and nowhere else. Showing it in every folder's list would put a chat from
  // one folder in the list of another, which is what the per-mode split
  // exists to prevent.
  const chat = session("c1", { mode: "chat", workspace: "" });
  assert.equal(sessionBelongsToScope(chat, "chat", "/ws"), false);
  assert.equal(sessionBelongsToScope(chat, "chat", ""), true);
});

test("every chat shows up in exactly one chat list", () => {
  // The lists must be disjoint: a chat filed under a folder, a chat filed
  // under another folder, and a chat filed under no folder at all each belong
  // to one list, and the folderless one never leaks into the others.
  const sessions = [
    session("c1", { mode: "chat", workspace: "/ws/a" }),
    session("c2", { mode: "chat", workspace: "/ws/b" }),
    session("c3", { mode: "chat", workspace: "" }),
  ];

  assert.deepEqual(
    filterSessionsForScope(sessions, "chat", "/ws/a").map((s) => s.id),
    ["c1"]
  );
  assert.deepEqual(
    filterSessionsForScope(sessions, "chat", "/ws/b").map((s) => s.id),
    ["c2"]
  );
  assert.deepEqual(
    filterSessionsForScope(sessions, "chat", "").map((s) => s.id),
    ["c3"]
  );
});

test("sessionBelongsToScope requires an exact folder in code mode", () => {
  const code = session("k1", { mode: "code", workspace: "" });
  assert.equal(sessionBelongsToScope(code, "code", "/ws"), false);
  assert.equal(sessionBelongsToScope(code, "code", ""), true);
});

test("sessionBelongsToScope ignores trailing whitespace in the folder", () => {
  const chat = session("c1", { mode: "chat", workspace: " /ws " });
  assert.equal(sessionBelongsToScope(chat, "chat", "/ws"), true);
});

test("filterSessionsForScope splits the two modes' lists even when they share a folder", () => {
  const sessions = [
    session("chat-in-ws", { mode: "chat", workspace: "/ws" }),
    session("code-in-ws", { mode: "code", workspace: "/ws" }),
    session("code-in-other", { mode: "code", workspace: "/other" }),
    session("chat-in-other", { mode: "chat", workspace: "/other" }),
  ];

  const chats = filterSessionsForScope(sessions, "chat", "/ws").map((s) => s.id);
  assert.deepEqual(chats, ["chat-in-ws"]);

  const code = filterSessionsForScope(sessions, "code", "/ws").map((s) => s.id);
  assert.deepEqual(code, ["code-in-ws"]);
});

test("filterSessionsForScope respects the archive flag", () => {
  const sessions = [
    session("live", { mode: "code", workspace: "/ws" }),
    session("filed", { mode: "code", workspace: "/ws", archived: true }),
  ];

  assert.deepEqual(
    filterSessionsForScope(sessions, "code", "/ws").map((s) => s.id),
    ["live"]
  );
  assert.deepEqual(
    filterSessionsForScope(sessions, "code", "/ws", { showArchived: true }).map(
      (s) => s.id
    ),
    ["filed"]
  );
});

test("filterSessionsForScope filters by the search needle on the title", () => {
  const sessions = [
    session("a", { title: "Refactor the parser", mode: "code", workspace: "/ws" }),
    session("b", { title: "Write a test", mode: "code", workspace: "/ws" }),
  ];

  assert.deepEqual(
    filterSessionsForScope(sessions, "code", "/ws", { needle: "parser" }).map(
      (s) => s.id
    ),
    ["a"]
  );
  assert.deepEqual(
    filterSessionsForScope(sessions, "code", "/ws", { needle: "PARSER" }).map(
      (s) => s.id
    ),
    ["a"]
  );
});

test("filterSessionsForScope returns nothing for an empty list", () => {
  assert.deepEqual(filterSessionsForScope([], "chat", "/ws"), []);
});

test("sessionTargetMode returns the mode a session opens in", () => {
  // A chat session with a workspace used to be routed to code, because the
  // workspace was read as the mode.
  const chat = session("c1", { mode: "chat", workspace: "/ws" });
  assert.equal(sessionTargetMode(chat), "chat");
});

test("sessionTargetMode falls back to code for a session with no mode", () => {
  const legacy = session("c1");
  delete legacy.mode;
  assert.equal(sessionTargetMode(legacy), "code");
});

test("isWorkspaceVisibleInMode hides Default and Code-only folders in Chat mode", () => {
  const modeMap: Record<AppMode, string[]> = {
    code: ["/code/repo"],
    chat: ["/notes/research"],
  };

  assert.equal(
    isWorkspaceVisibleInMode({ path: "/default", isDefault: true }, "chat", modeMap),
    false
  );
  assert.equal(
    isWorkspaceVisibleInMode({ path: "/default", isDefault: true }, "code", modeMap),
    true
  );
  assert.equal(
    isWorkspaceVisibleInMode({ path: "/code/repo", isDefault: false }, "chat", modeMap),
    false
  );
  assert.equal(
    isWorkspaceVisibleInMode({ path: "/legacy/repo", isDefault: false }, "chat", modeMap),
    false
  );
  assert.equal(
    isWorkspaceVisibleInMode({ path: "/legacy/repo", isDefault: false }, "code", modeMap),
    true
  );
  assert.equal(
    isWorkspaceVisibleInMode({ path: "/notes/research", isDefault: false }, "chat", modeMap),
    true
  );
});

test("resolveInitialChatScope defaults to General Chat unless an explicit Chat folder is stored", () => {
  assert.deepEqual(resolveInitialChatScope("", false, ["/notes"]), {
    workspacePath: "",
    noFolderChosen: true,
  });
  assert.deepEqual(resolveInitialChatScope("/code/repo", false, ["/notes"]), {
    workspacePath: "",
    noFolderChosen: true,
  });
  assert.deepEqual(resolveInitialChatScope("/notes", true, ["/notes"]), {
    workspacePath: "",
    noFolderChosen: true,
  });
  assert.deepEqual(resolveInitialChatScope("/notes", false, ["/notes"]), {
    workspacePath: "/notes",
    noFolderChosen: false,
  });
});

test("reconcileModeWorkspaceScope resets polluted Chat scopes to General Chat instead of Default Workspace", () => {
  const workspaces = [
    { path: "/default", isDefault: true },
    { path: "/code/repo", isDefault: false },
    { path: "/notes", isDefault: false },
  ];
  const modeMap: Record<AppMode, string[]> = {
    code: ["/code/repo"],
    chat: ["/notes"],
  };

  // Polluted with Default Workspace -> resets to General Chat
  assert.deepEqual(
    reconcileModeWorkspaceScope(
      "chat",
      { workspacePath: "/default", sessionId: null, noFolderChosen: false },
      workspaces,
      modeMap
    ),
    { workspacePath: "", noFolderChosen: true }
  );

  // Polluted with Code-only workspace -> resets to General Chat
  assert.deepEqual(
    reconcileModeWorkspaceScope(
      "chat",
      { workspacePath: "/code/repo", sessionId: null, noFolderChosen: false },
      workspaces,
      modeMap
    ),
    { workspacePath: "", noFolderChosen: true }
  );

  // Valid attached Chat folder -> untouched
  assert.equal(
    reconcileModeWorkspaceScope(
      "chat",
      { workspacePath: "/notes", sessionId: "s1", noFolderChosen: false },
      workspaces,
      modeMap
    ),
    null
  );

  // Code mode with missing folder -> falls back to Default Workspace
  assert.deepEqual(
    reconcileModeWorkspaceScope(
      "code",
      { workspacePath: "/missing", sessionId: null },
      workspaces,
      modeMap
    ),
    { workspacePath: "/default", noFolderChosen: false }
  );
});
