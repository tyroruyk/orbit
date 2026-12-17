import { useCallback, useEffect, useRef, useState } from "react";

import type {
  ChatMessage,
  ChatSource,
  SubagentLane,
  ToolExecutionTrace,
} from "../../lib/types";

/**
 * The streaming reply that renders below the transcript.
 *
 * An assistant reply is only written to the database once the turn ends, so a
 * transcript reload that lands mid-generation reads back a copy without it.
 * The console renders that reply on its own, below the transcript, so it has
 * to be kept apart from the messages that belong in the list.
 */
export type StreamingTail = ChatMessage & { streaming: true };

type UseAgentStreamOptions = {
  /**
   * Called with the live reply whenever it changes, so it can be filed under
   * the session it belongs to and merged back in after a transcript reload.
   */
  onTail?: (tail: StreamingTail) => void;
};

type UseAgentStreamResult = {
  /** The live reply, or `null` when no turn is generating. */
  streamingMsg: ChatMessage | null;
  /** Begin a turn: reset the accumulators and publish an empty tail. */
  beginTurn: () => void;
  /** Append streamed text to the reply. */
  appendContent: (text: string) => void;
  /** Append streamed reasoning text to the reply. */
  appendThinking: (text: string) => void;
  /** Add or update a tool trace on the reply. */
  upsertTool: (call: ToolExecutionTrace) => void;
  /** Merge a live subagent/probe lane update into its parent tool trace. */
  upsertSubagentLane: (parentCallId: string, lane: SubagentLane) => void;
  /** Attach retrieved folder sources to the reply. */
  setSources: (sources: ChatSource[]) => void;
  /**
   * The content accumulated so far, for the final message.
   *
   * These are refs rather than getters so their identity is stable across
   * renders and they can be listed in a `useCallback` dependency array.
   */
  contentRef: React.MutableRefObject<string>;
  thinkingRef: React.MutableRefObject<string>;
  toolsRef: React.MutableRefObject<ToolExecutionTrace[]>;
  sourcesRef: React.MutableRefObject<ChatSource[]>;
  startedAtRef: React.MutableRefObject<number>;
  /** Clear the tail and stop any pending flush. */
  endTurn: () => void;
  /**
   * Restore a tail that was recovered from a transcript reload.
   *
   * The reload reads the live reply back out of the in-flight list, so the
   * accumulators are re-seeded from it and the reply is published again.
   */
  restoreTail: (tail: ChatMessage) => void;
};

const TAIL_ID = "streaming_tail";

/**
 * Owns the streaming reply of a turn.
 *
 * Streamed tokens arrive one at a time over the Tauri channel. Writing each
 * one straight into React state would re-render the console on every token,
 * which is what makes a long reply feel janky. Instead the tokens accumulate
 * in refs and are published to React on an animation frame, so the reply
 * updates at most once per frame no matter how fast the tokens arrive.
 */
export function useAgentStream(options: UseAgentStreamOptions = {}): UseAgentStreamResult {
  const { onTail } = options;

  const [streamingMsg, setStreamingMsg] = useState<ChatMessage | null>(null);

  const contentRef = useRef("");
  const thinkingRef = useRef("");
  const toolsRef = useRef<ToolExecutionTrace[]>([]);
  const toolsVersionRef = useRef(0);
  const publishedToolsVersionRef = useRef(-1);
  const publishedToolsRef = useRef<ToolExecutionTrace[] | undefined>(undefined);
  const sourcesRef = useRef<ChatSource[]>([]);
  const startedAtRef = useRef<number>(Date.now());
  const frameRef = useRef<number | null>(null);
  const onTailRef = useRef(onTail);

  // Keep the latest callback reachable from the flush without re-creating it.
  useEffect(() => {
    onTailRef.current = onTail;
  }, [onTail]);

  const publish = useCallback(() => {
    frameRef.current = null;
    if (toolsVersionRef.current !== publishedToolsVersionRef.current) {
      publishedToolsRef.current =
        toolsRef.current.length > 0 ? [...toolsRef.current] : undefined;
      publishedToolsVersionRef.current = toolsVersionRef.current;
    }
    const tail: StreamingTail = {
      id: TAIL_ID,
      role: "assistant",
      content: contentRef.current,
      thinking: thinkingRef.current,
      toolCalls: publishedToolsRef.current,
      sources: sourcesRef.current.length > 0 ? [...sourcesRef.current] : undefined,
      startedAt: startedAtRef.current,
      streaming: true,
    };
    setStreamingMsg(tail);
    onTailRef.current?.(tail);
  }, []);

  const schedulePublish = useCallback(() => {
    if (frameRef.current !== null) return;
    frameRef.current = window.requestAnimationFrame(publish);
  }, [publish]);

  // Cancel a pending frame when the component unmounts.
  useEffect(() => {
    return () => {
      if (frameRef.current !== null) {
        window.cancelAnimationFrame(frameRef.current);
        frameRef.current = null;
      }
    };
  }, []);

  const beginTurn = useCallback(() => {
    contentRef.current = "";
    thinkingRef.current = "";
    toolsRef.current = [];
    toolsVersionRef.current += 1;
    publishedToolsVersionRef.current = toolsVersionRef.current;
    publishedToolsRef.current = undefined;
    sourcesRef.current = [];
    startedAtRef.current = Date.now();
    if (frameRef.current !== null) {
      window.cancelAnimationFrame(frameRef.current);
      frameRef.current = null;
    }
    const tail: StreamingTail = {
      id: TAIL_ID,
      role: "assistant",
      content: "",
      startedAt: startedAtRef.current,
      streaming: true,
    };
    setStreamingMsg(tail);
    onTailRef.current?.(tail);
  }, []);

  const appendContent = useCallback(
    (text: string) => {
      contentRef.current += text;
      schedulePublish();
    },
    [schedulePublish]
  );

  const appendThinking = useCallback(
    (text: string) => {
      thinkingRef.current += text;
      schedulePublish();
    },
    [schedulePublish]
  );

  const upsertTool = useCallback(
    (call: ToolExecutionTrace) => {
      const index = toolsRef.current.findIndex((tool) => tool.id === call.id);
      if (index >= 0) {
        const existingLanes = toolsRef.current[index].arguments?._lanes;
        const nextLanes = call.arguments?._lanes;
        toolsRef.current[index] =
          existingLanes && !nextLanes
            ? { ...call, arguments: { ...call.arguments, _lanes: existingLanes } }
            : call;
      } else {
        toolsRef.current.push(call);
      }
      toolsVersionRef.current += 1;
      schedulePublish();
    },
    [schedulePublish]
  );

  const upsertSubagentLane = useCallback(
    (parentCallId: string, lane: SubagentLane) => {
      const index = toolsRef.current.findIndex((tool) => tool.id === parentCallId);
      if (index < 0) return;
      const parent = toolsRef.current[index];
      const existingRaw = parent.arguments?._lanes;
      const existing: SubagentLane[] = Array.isArray(existingRaw)
        ? (existingRaw as SubagentLane[]).slice()
        : [];
      const laneIdx = existing.findIndex((item) => item.laneId === lane.laneId);
      if (laneIdx >= 0) existing[laneIdx] = { ...existing[laneIdx], ...lane };
      else existing.push(lane);
      toolsRef.current[index] = {
        ...parent,
        arguments: {
          ...parent.arguments,
          _lanes: existing,
        },
      };
      toolsVersionRef.current += 1;
      schedulePublish();
    },
    [schedulePublish]
  );

  const setSources = useCallback(
    (sources: ChatSource[]) => {
      sourcesRef.current = sources;
      schedulePublish();
    },
    [schedulePublish]
  );

  const endTurn = useCallback(() => {
    if (frameRef.current !== null) {
      window.cancelAnimationFrame(frameRef.current);
      frameRef.current = null;
    }
    setStreamingMsg(null);
  }, []);

  const restoreTail = useCallback((tail: ChatMessage) => {
    if (frameRef.current !== null) {
      window.cancelAnimationFrame(frameRef.current);
      frameRef.current = null;
    }
    contentRef.current = tail.content;
    thinkingRef.current = tail.thinking ?? "";
    toolsRef.current = tail.toolCalls ? [...tail.toolCalls] : [];
    toolsVersionRef.current += 1;
    publishedToolsVersionRef.current = toolsVersionRef.current;
    publishedToolsRef.current = tail.toolCalls;
    sourcesRef.current = tail.sources ? [...tail.sources] : [];
    startedAtRef.current = tail.startedAt ?? Date.now();
    setStreamingMsg(tail);
  }, []);

  return {
    streamingMsg,
    beginTurn,
    appendContent,
    appendThinking,
    upsertTool,
    upsertSubagentLane,
    setSources,
    contentRef,
    thinkingRef,
    toolsRef,
    sourcesRef,
    startedAtRef,
    endTurn,
    restoreTail,
  };
}
