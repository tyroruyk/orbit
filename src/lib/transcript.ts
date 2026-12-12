import type { ChatMessage } from "./types.ts";

/**
 * Whether the live reply belongs to the conversation on screen.
 *
 * A turn keeps generating after the user switches chats, so the live reply
 * belongs to the chat that started it. Rendering it in whatever chat happens
 * to be open put one conversation's reply inside another's transcript.
 *
 * A reply with no owner yet has not been filed under a session, so it belongs
 * to whatever is on screen.
 */
export function streamingReplyBelongsTo(
  ownerSessionId: string | null,
  viewingSessionId: string | null | undefined
): boolean {
  if (!ownerSessionId) return true;
  return ownerSessionId === (viewingSessionId ?? null);
}

/**
 * Split the messages of a turn into the ones that belong in the transcript
 * and the streaming reply that renders below it.
 *
 * An assistant reply is only written to the database once the turn ends, so a
 * transcript reload that lands mid-generation reads back a copy without it.
 * The console renders that reply on its own, below the transcript, so it has
 * to be kept apart from the messages that belong in the list.
 */
export function splitStreamingTail(
  inFlight: ChatMessage[]
): { settled: ChatMessage[]; tail: ChatMessage | null } {
  const tail = inFlight.find((message) => message.streaming === true) ?? null;
  const settled = inFlight.filter((message) => message !== tail);
  return { settled, tail };
}

/**
 * Merge a reloaded transcript with the messages that are still in flight.
 *
 * A message can be in both: the user turn is written to the database *and*
 * still held locally, so the reload can land between those two facts and
 * show the turn twice. The stored copy wins in that case.
 */
export function mergeTranscript(
  stored: ChatMessage[],
  inFlight: ChatMessage[]
): ChatMessage[] {
  const seen = new Set(
    stored.map((message) => `${message.role}\u0000${message.content}`)
  );

  const unique = inFlight.filter(
    (message) => !seen.has(`${message.role}\u0000${message.content}`)
  );

  return [...stored, ...unique];
}
