import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { CommentThread } from "../api";
import { CommentBox, loadCommentAuthor } from "./Comments";

const thread = (resolved: boolean): CommentThread => ({
  sheet: 0,
  row: 1,
  col: 2,
  resolved,
  entries: [
    { id: "{1}", author: "박", date: "2026-01-02T03:04:05Z", text: "@김 확인 <부탁>" },
    { id: "{2}", author: "김", date: "", text: "네" },
  ],
});

const box = (author: string, t?: CommentThread, preview = false) => {
  const done = async () => true;
  return renderToStaticMarkup(
    <CommentBox x={0} y={0} author={author} thread={t} preview={preview} onAuthor={() => {}} onAdd={done} onEdit={done} onDelete={done} onResolve={done} onClose={() => {}} />,
  );
};

describe("댓글", () => {
  it("asks for a name before the first comment, and never fills one in", () => {
    const html = box("");
    expect(html).toContain("댓글에 표시할 이름");
    expect(html).not.toContain("<textarea");
    expect(loadCommentAuthor()).toBe("");
  });

  it("offers edit and delete for one's own entries only, and no reply once resolved", () => {
    const html = box("김", thread(false));
    expect(html.match(/>편집</g)).toHaveLength(1);
    expect(html.match(/>삭제</g)).toHaveLength(1);
    expect(html).toContain("@김 확인 &lt;부탁&gt;");
    expect(html).toContain(">해결<");
    expect(html).toContain("<textarea");
    const resolved = box("김", thread(true));
    expect(resolved).toContain("다시 열기");
    expect(resolved).not.toContain("<textarea");
  });

  it("has nothing to press while it is only a preview", () => {
    expect(box("김", thread(false), true)).not.toContain("<button");
  });
});
