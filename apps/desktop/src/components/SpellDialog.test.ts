import { describe, expect, it, vi } from "vitest";
import type { SpellStep } from "../api";
import { dictionaryNotes, untilStop } from "./SpellDialog";

const working: SpellStep = { kind: "working", done: 1, total: 3 };

describe("spelling check", () => {
  it("reads chunks until a step needs the user", async () => {
    const steps: SpellStep[] = [working, working, { kind: "wrap" }];
    const progress = vi.fn();
    expect(await untilStop(async () => steps.shift()!, () => false, progress)).toEqual({ kind: "wrap" });
    expect(progress).toHaveBeenCalledTimes(2);
  });

  it("asks for no more chunks once cancelled", async () => {
    let cancelled = false;
    const next = vi.fn(async () => working);
    expect(await untilStop(next, () => cancelled, () => (cancelled = true))).toBeNull();
    expect(next).toHaveBeenCalledTimes(2);
  });

  it("says when Korean words are skipped", () => {
    const latin = { script: "latin" as const, loaded: false, partial: false };
    expect(dictionaryNotes({ dictionaries: [latin], user_words: 0, folder: "" })).toEqual(["한국어 사전이 없어 한글 단어는 검사하지 않습니다."]);
    expect(dictionaryNotes({ dictionaries: [latin, { ...latin, script: "hangul" }], user_words: 0, folder: "" })).toEqual([]);
  });
});
