const SUMMARY_INTENT =
  /\b(?:summar(?:y|ize|ise|ization|isation)|overview)\b|\bwhat(?:'s| is) (?:in|inside|contained in)\b/i;
const COLLECTION_TARGET =
  /\b(?:knowledge\s*base|collection|all(?: of)?(?: the)? (?:files?|documents?|sources?)|every(?:thing)? in (?:the )?(?:knowledge base|collection))\b/i;

const GENERIC_REQUEST_WORDS = new Set([
  "a",
  "about",
  "all",
  "an",
  "base",
  "brief",
  "can",
  "collection",
  "could",
  "do",
  "does",
  "everything",
  "for",
  "give",
  "in",
  "inside",
  "is",
  "it",
  "knowledge",
  "me",
  "my",
  "of",
  "on",
  "our",
  "overview",
  "please",
  "quick",
  "short",
  "summarisation",
  "summarise",
  "summarization",
  "summarize",
  "summary",
  "that",
  "the",
  "this",
  "tell",
  "thing",
  "what",
  "what's",
  "whole",
  "will",
  "would",
  "you",
]);

function isGenericKnowledgeBaseRequest(text: string): boolean {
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

export function isKnowledgeBaseOverviewRequest(
  question: string,
  priorUserMessages: string[]
): boolean {
  if (
    SUMMARY_INTENT.test(question) &&
    (isGenericKnowledgeBaseRequest(question) || COLLECTION_TARGET.test(question))
  ) {
    return true;
  }

  const previousUserMessage =
    priorUserMessages[priorUserMessages.length - 1] ?? "";
  const clarifiesKnowledgeBase = /\b(?:knowledge\s*base|collection|base)\b/i.test(
    question
  );

  return (
    clarifiesKnowledgeBase &&
    isGenericKnowledgeBaseRequest(question) &&
    SUMMARY_INTENT.test(previousUserMessage)
  );
}
