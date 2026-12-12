import assert from "node:assert/strict";
import { test } from "node:test";

import {
  mergeTranscript,
  splitStreamingTail,
  streamingReplyBelongsTo,
} from "./transcript.ts";
import type { ChatMessage } from "./types.ts";

function message(
  id: string,
  overrides: Partial<ChatMessage> = {}
): ChatMessage {
  return {
    id,
    role: "assistant",
    content: "",
    ...overrides,
  };
}

test("splitStreamingTail pulls the streaming reply out of the transcript", () => {
  // The assistant reply is only persisted once the turn ends, so a reload
  // that lands mid-generation reads back a transcript without it. It renders
  // on its own below the transcript, so it has to be kept apart.
  const inFlight = [
    message("u_1", { role: "user", content: "Explain this repo" }),
    message("streaming_tail", {
      role: "assistant",
      content: "Here is what I found so far",
      streaming: true,
    }),
  ];

  const { settled, tail } = splitStreamingTail(inFlight);
  assert.equal(settled.length, 1);
  assert.equal(settled[0].id, "u_1");
  assert.ok(tail);
  assert.equal(tail?.content, "Here is what I found so far");
});

test("splitStreamingTail has no tail when nothing is streaming", () => {
  const inFlight = [
    message("u_1", { role: "user", content: "Hi" }),
  ];

  const { settled, tail } = splitStreamingTail(inFlight);
  assert.equal(settled.length, 1);
  assert.equal(tail, null);
});

test("mergeTranscript keeps the live reply the store does not have yet", () => {
  // The reported bug: switching to another chat and back while a reply was
  // still generating made the console come up empty.
  //
  // The reply is only written to the database when the turn ends, so the
  // stored transcript has the user turn but not the reply. Replacing the
  // local state with that copy is what blanked the console.
  const stored = [
    message("db_1", { role: "user", content: "Explain this repo" }),
  ];
  const inFlight = [
    message("u_1", { role: "user", content: "Explain this repo" }),
  ];

  const merged = mergeTranscript(stored, inFlight);
  assert.equal(merged.length, 1);
  assert.equal(merged[0].id, "db_1");
});

test("mergeTranscript keeps a message the store does not have yet", () => {
  const stored = [
    message("db_1", { role: "user", content: "Explain this repo" }),
  ];
  const inFlight = [
    message("u_1", { role: "user", content: "Something else" }),
  ];

  const merged = mergeTranscript(stored, inFlight);
  assert.equal(merged.length, 2);
});

test("mergeTranscript drops a message the store already has", () => {
  // The user turn is written to the database and still held locally, so a
  // reload that lands in that window sees it twice.
  const stored = [message("db_1", { role: "user", content: "Hello" })];
  const inFlight = [message("u_1", { role: "user", content: "Hello" })];

  const merged = mergeTranscript(stored, inFlight);
  assert.equal(merged.length, 1);
  assert.equal(merged[0].id, "db_1");
});

test("mergeTranscript keeps messages that differ in role", () => {
  // Same text, different roles: two distinct messages, not a duplicate.
  const stored = [message("db_1", { role: "user", content: "Hi" })];
  const inFlight = [message("a_1", { role: "assistant", content: "Hi" })];

  const merged = mergeTranscript(stored, inFlight);
  assert.equal(merged.length, 2);
});

test("a reload mid-generation keeps the reply on screen", () => {
  // The whole scenario: a turn is running, the user leaves for another chat
  // and comes back. The reload must restore both the stored transcript and
  // the live reply.
  const stored = [
    message("db_1", { role: "user", content: "Explain this repo" }),
  ];
  const inFlight = [
    message("u_1", { role: "user", content: "Explain this repo" }),
    message("streaming_tail", {
      role: "assistant",
      content: "Here is what I found so far",
      streaming: true,
    }),
  ];

  const { settled, tail } = splitStreamingTail(inFlight);
  const merged = mergeTranscript(stored, settled);

  assert.equal(merged.length, 1);
  assert.equal(merged[0].role, "user");
  assert.ok(tail, "the live reply must survive the reload");
  assert.equal(tail?.content, "Here is what I found so far");
});

test("a live reply is shown in the chat it belongs to", () => {
  // The turn keeps generating after the user switches chats, so the reply
  // belongs to the chat that started it.
  assert.equal(streamingReplyBelongsTo("s1", "s1"), true);
});

test("a live reply is hidden from another chat", () => {
  // The bug: the reply was rendered in whatever chat happened to be open, so
  // one conversation's reply appeared inside another's transcript.
  assert.equal(streamingReplyBelongsTo("s1", "s2"), false);
});

test("a live reply with no owner belongs to the chat on screen", () => {
  // The reply has not been filed under a session yet, so it belongs to
  // whatever is open.
  assert.equal(streamingReplyBelongsTo(null, "s1"), true);
  assert.equal(streamingReplyBelongsTo(null, null), true);
  assert.equal(streamingReplyBelongsTo(null, undefined), true);
});

test("a live reply is hidden when no chat is open", () => {
  // An owned reply with nothing on screen has nowhere to render.
  assert.equal(streamingReplyBelongsTo("s1", null), false);
  assert.equal(streamingReplyBelongsTo("s1", undefined), false);
});
