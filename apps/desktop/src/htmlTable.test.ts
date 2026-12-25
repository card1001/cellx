import { describe, expect, it } from "vitest";
import { cssColor, readHtmlTable, readValue, textWithoutFormulas } from "./htmlTable";

describe("readValue", () => {
  it("reads numbers, percent and money", () => {
    expect(readValue("1,234.50", "ko-KR")).toEqual({ number: 1234.5, num_fmt: "#,##0.00" });
    expect(readValue("-12%", "en-US")).toEqual({ number: -0.12, num_fmt: "0%" });
    expect(readValue("(₩1,000)", "ko-KR")).toEqual({ number: -1000, num_fmt: '"₩"#,##0' });
    expect(readValue("5,000원", "ko-KR")).toEqual({ number: 5000, num_fmt: '#,##0"원"' });
    expect(readValue("42", "ja-JP")?.number).toBe(42);
  });
  it("keeps codes, long numbers and formulas as text", () => {
    for (const t of ["00123", "1234567890123456", "1,23", "=1+1", "1.2.3", "2024-02-30"]) expect(readValue(t, "ko-KR"), t).toBeNull();
  });
  it("reads dates as the locale writes them", () => {
    expect(readValue("2024-03-05", "ko-KR")).toEqual({ number: 45356, date: true, num_fmt: "yyyy-mm-dd" });
    expect(readValue("2024. 3. 5.", "ko-KR")?.number).toBe(45356);
    expect(readValue("2024年3月5日", "ja-JP")?.number).toBe(45356);
    expect(readValue("3/5/2024", "en-US")?.number).toBe(45356);
    expect(readValue("Mar 5, 2024", "en-US")?.number).toBe(45356);
    expect(readValue("3/5/2024", "ko-KR")).toBeNull();
    expect(readValue("2024-03-05 12:00", "ko-KR")?.number).toBe(45356.5);
  });
});

describe("readHtmlTable", () => {
  it("reads styles, links, merges and ignores anything that would load or run", () => {
    const t = readHtmlTable(
      `<html><head><script>alert(1)</script></head><body><!--StartFragment--><table>
        <tr><th colspan="2">제목</th></tr>
        <tr style="background-color: rgb(255, 255, 0)"><td><span style="color:#f00;font-weight:700">=1+1</span><img src="https://evil.example/x.png" onerror="alert(1)"></td>
        <td><a href="https://example.com/?a=1&amp;b=2">링크</a></td></tr>
        <tr><td rowspan="2"><a href="javascript:alert(1)">x</a></td><td>1,000</td></tr>
        <tr><td>a<br>b</td></tr>
      </table><!--EndFragment--></body></html>`,
      "ko-KR",
    )!;
    expect([t.rows, t.cols]).toEqual([4, 2]);
    expect(t.merges).toEqual([{ r: 0, c: 0, h: 1, w: 2 }, { r: 2, c: 0, h: 2, w: 1 }]);
    expect(t.cells[0]).toMatchObject({ text: "제목", bold: true });
    expect(t.cells[1]).toEqual({ r: 1, c: 0, text: "=1+1", bold: true, color: "#ff0000", fill: "#ffff00" });
    expect(t.cells[2].link).toBe("https://example.com/?a=1&b=2");
    expect(t.cells[3].link).toBeUndefined();
    expect(t.cells[4]).toMatchObject({ number: 1000, num_fmt: "#,##0" });
    expect(t.cells[5]).toMatchObject({ r: 3, c: 1, text: "a\nb", wrap: true });
  });

  it("uses Excel's stored numbers and number formats, never its formulas", () => {
    const t = readHtmlTable(
      `<html xmlns:x="urn:schemas-microsoft-com:office:excel"><head><style><!--
        .xl65 {mso-number-format:"\\#\\,\\#\\#0";}
        .xl66 {mso-number-format:"Short Date"; font-weight:700;}
        .xl67 {mso-number-format:"\\@";}
      --></style></head><body><table>
      <tr><td class=xl65 align=right x:num="1234.5678" x:fmla="=A1*2">1,235</td><td class=xl66 x:num="45356">2024-03-05</td><td class=xl67>0012</td></tr>
      </table></body></html>`,
      "ko-KR",
    )!;
    expect(t.cells[0]).toEqual({ r: 0, c: 0, text: "1,235", number: 1234.5678, num_fmt: "#,##0", date: false });
    expect(t.cells[1]).toMatchObject({ number: 45356, num_fmt: "yyyy-mm-dd", date: true, bold: true });
    expect(t.cells[2]).toEqual({ r: 0, c: 2, text: "0012", num_fmt: "@" });
  });

  it("leaves other clipboards to the plain text paste", () => {
    expect(readHtmlTable("<p>글</p>", "ko-KR")).toBeNull();
    expect(readHtmlTable("<p>앞</p><table><tr><td>1</td></tr></table>", "ko-KR")).toBeNull();
    expect(readHtmlTable("<table><tr><td><table><tr><td>1</td></tr></table></td></tr></table>", "ko-KR")).toBeNull();
  });

  it("reads colours", () => {
    expect(cssColor("yellow none repeat")).toBe("#ffff00");
    expect(cssColor("rgba(0, 0, 0, 0)")).toBeUndefined();
    expect(cssColor("windowtext")).toBeUndefined();
  });
});

describe("textWithoutFormulas", () => {
  it("keeps formula-like fields of an HTML clipboard as text", () => {
    expect(textWithoutFormulas("=1+1\t+A1\r\n-SUM(A1)\t-5\t+3.5%\ta=b")).toBe("'=1+1\t'+A1\r\n'-SUM(A1)\t-5\t+3.5%\ta=b");
  });
});
