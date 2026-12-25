#!/usr/bin/env python3
"""성능 비교에 쓰는 xlsx를 만든다(표준 라이브러리만, 항상 같은 내용).

  python3 scripts/perf/fixtures.py <폴더>

values.xlsx  10만 행 × 10열: 숫자, 공유 문자열, 날짜, 수식 2열
styles.xlsx  2만 행 × 20열, 셀 서식 4,000가지
cf.xlsx      5천 행 × 20열, 조건부 서식 규칙 400개
"""
import random
import sys
import zipfile
from pathlib import Path

NS = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG = "http://schemas.openxmlformats.org/package/2006"
HEAD = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
REGIONS = ["서울", "부산", "대구", "인천", "광주", "대전", "울산", "세종"]


def name(col):
    out = ""
    while col:
        col, r = divmod(col - 1, 26)
        out = chr(65 + r) + out
    return out


def styles_xml(variants=0, dxfs=0):
    """The four plain formats, then `variants` different ones."""
    fonts = ['<font><sz val="11"/><name val="맑은 고딕"/><family val="2"/></font>']
    fills = ['<fill><patternFill patternType="none"/></fill>', '<fill><patternFill patternType="gray125"/></fill>']
    borders = ["<border><left/><right/><top/><bottom/><diagonal/></border>"]
    xfs = ['<xf numFmtId="%d" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>' % n for n in (0, 14, 3, 10)]
    for i in range(50):
        fonts.append('<font>%s<sz val="%d"/><color rgb="FF%06X"/><name val="맑은 고딕"/><family val="2"/></font>' % ("<b/>" if i % 2 else "", 9 + i % 6, i * 40503 % 0xFFFFFF))
        fills.append('<fill><patternFill patternType="solid"><fgColor rgb="FF%06X"/><bgColor indexed="64"/></patternFill></fill>' % (0xFFFFFF - i * 30011 % 0x7F7F7F))
    for i in range(20):
        side = '<%s style="' + ["thin", "medium", "dashed", "dotted"][i % 4] + '"><color rgb="FF%06X"/></%s>' % (i * 99991 % 0xFFFFFF, "%s")
        borders.append("<border>" + "".join(side % (s, s) for s in ("left", "right", "top", "bottom")) + "<diagonal/></border>")
    for i in range(variants):
        align = ["left", "center", "right"][i % 3]
        xfs.append(
            '<xf numFmtId="%d" fontId="%d" fillId="%d" borderId="%d" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="%s"%s/></xf>'
            % ([0, 3, 4, 10][i % 4], 1 + i % 50, 2 + i // 50 % 50, 1 + i // 7 % 20, align, ' vertical="center"' if i % 5 == 0 else "")
        )
    dxf = "".join('<dxf><font><color rgb="FF%06X"/></font><fill><patternFill><bgColor rgb="FF%06X"/></patternFill></fill></dxf>' % (i * 7919 % 0xFFFFFF, 0xFFFFFF - i * 5501 % 0x7F7F7F) for i in range(dxfs))

    def group(tag, items):
        return '<%s count="%d">%s</%s>' % (tag, len(items), "".join(items), tag)

    return (
        HEAD + '<styleSheet xmlns="%s">' % NS + group("fonts", fonts) + group("fills", fills) + group("borders", borders)
        + '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>' + group("cellXfs", xfs)
        + '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>'
        + '<dxfs count="%d">%s</dxfs><tableStyles count="0"/></styleSheet>' % (dxfs, dxf)
    )


def write(path, rows, strings, styles, tail=""):
    """One sheet. `rows` yields the XML of each row."""
    part = "application/vnd.openxmlformats-officedocument.spreadsheetml."
    parts = {
        "[Content_Types].xml": '<Types xmlns="%s/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>' % PKG
        + "".join('<Override PartName="/xl/%s" ContentType="%s%s+xml"/>' % (p, part, t) for p, t in (("workbook.xml", "sheet.main"), ("worksheets/sheet1.xml", "worksheet"), ("styles.xml", "styles"), ("sharedStrings.xml", "sharedStrings")))
        + "</Types>",
        "_rels/.rels": '<Relationships xmlns="%s/relationships"><Relationship Id="rId1" Type="%s/officeDocument" Target="xl/workbook.xml"/></Relationships>' % (PKG, REL),
        "xl/workbook.xml": '<workbook xmlns="%s" xmlns:r="%s"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>' % (NS, REL),
        "xl/_rels/workbook.xml.rels": '<Relationships xmlns="%s/relationships">' % PKG
        + "".join('<Relationship Id="rId%d" Type="%s/%s" Target="%s"/>' % (i, REL, t, p) for i, t, p in ((1, "worksheet", "worksheets/sheet1.xml"), (2, "styles", "styles.xml"), (3, "sharedStrings", "sharedStrings.xml")))
        + "</Relationships>",
        "xl/styles.xml": None,
        "xl/sharedStrings.xml": '<sst xmlns="%s" count="%d" uniqueCount="%d">%s</sst>' % (NS, len(strings), len(strings), "".join("<si><t>%s</t></si>" % s for s in strings)),
        "xl/worksheets/sheet1.xml": '<worksheet xmlns="%s"><sheetData>%s</sheetData>%s</worksheet>' % (NS, "".join(rows), tail),
    }
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as z:
        for part_name, text in parts.items():
            info = zipfile.ZipInfo(part_name, (2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, styles if text is None else HEAD + text)


def values(path, count=100_000):
    rng = random.Random(1)
    headers = ["번호", "지역", "고객", "날짜", "수량", "단가", "할인", "메모", "금액", "구분"]
    strings = headers + REGIONS + ["고객 %05d" % i for i in range(20_000)] + ["메모 %d번" % i for i in range(500)]
    customer, note = 10 + len(REGIONS), 10 + len(REGIONS) + 20_000

    def rows():
        yield '<row r="1">' + "".join('<c r="%s1" t="s"><v>%d</v></c>' % (name(i + 1), i) for i in range(10)) + "</row>"
        for r in range(2, count + 2):
            qty, price, off = rng.randint(1, 20), rng.randint(1, 200) * 1000, rng.randint(0, 30) / 100
            amount = qty * price * (1 - off)
            yield (
                f'<row r="{r}"><c r="A{r}"><v>{r + 100000}</v></c><c r="B{r}" t="s"><v>{10 + rng.randrange(8)}</v></c>'
                f'<c r="C{r}" t="s"><v>{customer + rng.randrange(20000)}</v></c><c r="D{r}" s="1"><v>{45292 + rng.randrange(900)}</v></c>'
                f'<c r="E{r}"><v>{qty}</v></c><c r="F{r}" s="2"><v>{price}</v></c><c r="G{r}" s="3"><v>{off}</v></c>'
                f'<c r="H{r}" t="s"><v>{note + rng.randrange(500)}</v></c><c r="I{r}" s="2"><f>E{r}*F{r}*(1-G{r})</f><v>{amount}</v></c>'
                f'<c r="J{r}" t="str"><f>IF(I{r}&gt;=1000000,"대","소")</f><v>{"대" if amount >= 1000000 else "소"}</v></c></row>'
            )

    write(path, rows(), strings, styles_xml())


def styled(path, count=20_000, cols=20, variants=4000):
    rng = random.Random(2)

    def rows():
        for r in range(1, count + 1):
            cells = "".join(
                f'<c r="{name(c)}{r}" s="{4 + rng.randrange(variants)}"' + (f' t="s"><v>{rng.randrange(8)}</v></c>' if c % 4 == 0 else f"><v>{rng.randrange(100000) / 4}</v></c>")
                for c in range(1, cols + 1)
            )
            yield f'<row r="{r}">{cells}</row>'

    write(path, rows(), REGIONS, styles_xml(variants))


def conditional(path, count=5_000, cols=20, rules=400):
    rng = random.Random(3)

    def rows():
        for r in range(1, count + 1):
            yield f'<row r="{r}">' + "".join(f'<c r="{name(c)}{r}"><v>{rng.randrange(1000)}</v></c>' for c in range(1, cols + 1)) + "</row>"

    out = []
    for i in range(rules):
        col, top = name(1 + i % cols), 1 + (i // cols) * 250
        ref = f"{col}{top}:{col}{top + 249}"
        cfvo = '<cfvo type="min"/><cfvo type="max"/>'
        body = [
            f'<cfRule type="cellIs" dxfId="{i % 50}" priority="{i + 1}" operator="greaterThan"><formula>{100 + i}</formula></cfRule>',
            f'<cfRule type="colorScale" priority="{i + 1}"><colorScale>{cfvo}<color rgb="FFF8696B"/><color rgb="FF63BE7B"/></colorScale></cfRule>',
            f'<cfRule type="dataBar" priority="{i + 1}"><dataBar>{cfvo}<color rgb="FF638EC6"/></dataBar></cfRule>',
            f'<cfRule type="expression" dxfId="{i % 50}" priority="{i + 1}"><formula>MOD({col}{top},{2 + i % 7})=0</formula></cfRule>',
        ][i // cols % 4]
        out.append(f'<conditionalFormatting sqref="{ref}">{body}</conditionalFormatting>')
    write(path, rows(), REGIONS, styles_xml(dxfs=50), "".join(out))


if __name__ == "__main__":
    folder = Path(sys.argv[1])
    folder.mkdir(parents=True, exist_ok=True)
    values(folder / "values.xlsx")
    styled(folder / "styles.xlsx")
    conditional(folder / "cf.xlsx")
