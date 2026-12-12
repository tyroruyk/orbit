const SUMMARY_INTENT =
  /\b(?:summar(?:y|ize|ise|ization|isation)|overview|takeaways?|highlights?|themes?|topics?|outline|study\s+guide)\b|\bwhat(?:'s| is) (?:in|inside|contained in|this about)\b|\bwhat are the (?:most )?important\b/i;
const COLLECTION_TARGET =
  /\b(?:folder|workspace|directory|knowledge\s*base|collection|all(?: of)?(?: the)? (?:files?|documents?|sources?|notes?)|every(?:thing)? in (?:the )?(?:folder|workspace|directory|knowledge base|collection)|these (?:files?|sources?|documents?))\b/i;

const GENERIC_REQUEST_WORDS = new Set([
  "a",
  "about",
  "all",
  "an",
  "are",
  "base",
  "brief",
  "can",
  "collection",
  "connections",
  "could",
  "covered",
  "directory",
  "do",
  "docs",
  "documents",
  "does",
  "everything",
  "files",
  "find",
  "folder",
  "for",
  "give",
  "guide",
  "highlights",
  "important",
  "in",
  "inside",
  "is",
  "it",
  "key",
  "knowledge",
  "main",
  "me",
  "most",
  "my",
  "notes",
  "of",
  "on",
  "our",
  "outline",
  "overview",
  "please",
  "points",
  "quick",
  "short",
  "study",
  "summarisation",
  "summarise",
  "summarization",
  "summarize",
  "summary",
  "takeaways",
  "that",
  "the",
  "themes",
  "these",
  "this",
  "tell",
  "thing",
  "topics",
  "what",
  "what's",
  "whole",
  "will",
  "workspace",
  "would",
  "you",
]);

function isGenericFolderRequest(text: string): boolean {
  const words: string[] =
    text
      .toLocaleLowerCase()
      .replace(/what's/g, "what is")
      .match(/[\p{L}\p{N}]+/gu) ?? [];
  return (
    words.length > 0 &&
    words.every((word) => GENERIC_REQUEST_WORDS.has(word))
  );
}

/**
 * Detect when the user is asking for a high-level overview or summary of the
 * attached folder rather than a narrow keyword lookup.
 */
export function isFolderOverviewRequest(
  question: string,
  priorUserMessages: string[]
): boolean {
  if (
    SUMMARY_INTENT.test(question) &&
    (isGenericFolderRequest(question) || COLLECTION_TARGET.test(question))
  ) {
    return true;
  }

  const previousUserMessage =
    priorUserMessages[priorUserMessages.length - 1] ?? "";
  const clarifiesFolder = /\b(?:folder|workspace|directory|knowledge\s*base|collection|base)\b/i.test(
    question
  );

  return (
    clarifiesFolder &&
    isGenericFolderRequest(question) &&
    SUMMARY_INTENT.test(previousUserMessage)
  );
}
