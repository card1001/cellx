"""ISO/IEC 29500-4의 sml.xsd에서 순서·기본값 검사에 쓰는 요약(sml_schema.txt)을 만듭니다.

    python3 make_schema.py <sml.xsd가 있는 폴더>

한 줄에 형식 하나: `형식 @속성:종류:기본값:필수 자식:형식:순서:최소:최대`. 첫 줄은 `파트의 첫 요소 → 형식`.
종류는 b(논리값)·n(수)·s(그 밖), 기본값이 없으면 `-`.
"""
import pathlib
import sys
import xml.etree.ElementTree as ET

XS = "{http://www.w3.org/2001/XMLSchema}"
root = ET.parse(pathlib.Path(sys.argv[1]) / "sml.xsd").getroot()
types = {t.get("name"): t for t in root.findall(XS + "complexType")}
groups = {t.get("name"): t for t in root.findall(XS + "group")}
attr_groups = {t.get("name"): t for t in root.findall(XS + "attributeGroup")}
simple = {t.get("name"): t for t in root.findall(XS + "simpleType")}
INTS = {"int", "unsignedInt", "unsignedShort", "unsignedByte", "double", "integer", "long", "unsignedLong", "byte", "short"}


def kind(t):
    t = t or "xsd:string"
    if t in ("xsd:boolean", "s:ST_OnOff"):
        return "b"
    if t.startswith("xsd:"):
        return "n" if t[4:] in INTS else "s"
    s = simple.get(t)
    r = s.find(XS + "restriction") if s is not None else None
    return kind(r.get("base")) if r is not None else "s"


def attrs(node):
    for a in node.findall(XS + "attribute"):
        if a.get("ref"):
            yield "r:" + a.get("ref").split(":")[1], "s", None, a.get("use") == "required"
        else:
            yield a.get("name"), kind(a.get("type")), a.get("default"), a.get("use") == "required"
    for g in node.findall(XS + "attributeGroup"):
        yield from attrs(attr_groups[g.get("ref")])


def children(node, pos, lo=1, hi="1"):
    """(이름, 형식, 순서, 최소, 최대) 목록과 다음 순서."""
    out = []
    for c in node:
        tag = c.tag.replace(XS, "")
        mn, mx = int(c.get("minOccurs", 1)), c.get("maxOccurs", "1")
        many = "u" if "u" in (hi, mx[0]) else mx
        if tag == "element" and c.get("name"):
            out.append((c.get("name"), c.get("type"), pos, min(lo, mn), many))
            pos += 1
        elif tag == "group":
            got, pos = children(groups[c.get("ref")], pos, min(lo, mn), many)
            out += got
        elif tag == "sequence":
            got, end = children(c, pos, min(lo, mn), many)
            # 되풀이되는 묶음 안의 순서는 보지 않습니다.
            out += [(n, t, pos, a, b) for n, t, _, a, b in got] if many == "u" else got
            pos = end
        elif tag == "choice":
            got, _ = children(c, pos, 0, many)
            out += [(n, t, pos, a, b) for n, t, _, a, b in got]
            pos += 1
    return out, pos


lines = ["roots " + " ".join(f"{e.get('name')}:{e.get('type')}" for e in root.findall(XS + "element"))]
for name, t in types.items():
    ext = t.find(f"{XS}simpleContent/{XS}extension")
    body = ext if ext is not None else t
    words = [f"@{n}:{k}:{'-' if d in (None, '') else d.replace(' ', '%20')}:{int(req)}" for n, k, d, req in attrs(body)]
    words += [f"{n}:{(ty or '-').split(':')[-1]}:{p}:{a}:{b}" for n, ty, p, a, b in children(body, 0)[0]]
    lines.append(" ".join([name, *words]))
(pathlib.Path(__file__).resolve().parent / "sml_schema.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
