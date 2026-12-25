import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FilePasswordDialog, OpenPasswordDialog } from "./FilePassword";

describe("password dialogs", () => {
  it("hides what is typed and says where the password applies", () => {
    const html = renderToStaticMarkup(<FilePasswordDialog encrypted={false} onDone={() => {}} />);
    expect(html.match(/type="password"/g)).toHaveLength(2);
    expect(html).toContain("CSV");
  });

  it("reports a wrong password", () => {
    const first = renderToStaticMarkup(<OpenPasswordDialog name="보호.xlsx" wrong={false} onDone={() => {}} />);
    const again = renderToStaticMarkup(<OpenPasswordDialog name="보호.xlsx" wrong onDone={() => {}} />);
    expect(first).toContain("보호.xlsx");
    expect(first).not.toContain('role="alert"');
    expect(again).toContain('role="alert"');
  });
});
