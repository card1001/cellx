"""열기 → 저장 비교(tests/xlsx_roundtrip.rs)의 시험 파일을 만듭니다.

    python3 make_fixtures.py            # XlsxWriter 3.2.9, openpyxl 3.1.5 (LibreOffice가 있으면 lo_*.xlsx도)

xw_*.xlsx는 XlsxWriter, op_*.xlsx는 openpyxl, lo_*.xlsx는 LibreOffice가 쓴 그대로이고, hand_*.xlsx는
두 라이브러리가 쓰지 못하는 요소와 파트를 스키마(ECMA-376, MS-XLSX)에 맞춰 손으로 넣은 것입니다.
"""
import datetime
import io
import pathlib
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
import zlib

import openpyxl
import xlsxwriter

HERE = pathlib.Path(__file__).resolve().parent
DATE = datetime.datetime(2024, 5, 1, 9, 30)
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
MAIN = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"


def png(w=8, h=8, rgb=(200, 40, 40)):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    rows = b"".join(b"\0" + bytes(rgb) * w for _ in range(h))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def freeze_zip(path):
    """같은 입력이면 같은 바이트가 되도록 압축 파일의 시각을 고정합니다."""
    src = zipfile.ZipFile(io.BytesIO(path.read_bytes()))
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as out:
        for n in src.namelist():
            out.writestr(zipfile.ZipInfo(n, (2024, 1, 1, 0, 0, 0)), src.read(n), zipfile.ZIP_DEFLATED)


# ------------------------------------------------------------------ XlsxWriter


def xw_sheets(path):
    wb = xlsxwriter.Workbook(path)
    wb.set_properties({"title": "제목 & 값", "subject": "주제", "author": "작성자", "manager": "관리자", "company": "회사", "category": "분류",
                       "keywords": "키 워드", "comments": "설명\n둘째 줄", "status": "초안", "hyperlink_base": "https://example.com/", "created": DATE})
    wb.set_custom_property("담당", "홍길동")
    wb.set_custom_property("건수", 12)
    wb.set_custom_property("비율", 1.5)
    wb.set_custom_property("승인", True)
    wb.set_custom_property("날짜", DATE)
    wb.set_calc_mode("manual")
    wb.set_size(1600, 1200)
    wb.set_tab_ratio(75)
    wb.define_name("Rate", "=0.1")
    wb.define_name("Area", "=View!$A$1:$B$3")
    wb.define_name("View!Local", "=View!$C$1")
    v = wb.add_worksheet("View")
    for r in range(12):
        for c in range(8):
            v.write_number(r, c, r * c + 0.5)
    v.write_formula("I1", "=SUM(Area)*Rate", None, 3.3)
    v.freeze_panes(2, 1, 5, 3)
    v.set_zoom(85)
    v.hide_gridlines(2)
    v.set_selection(6, 3, 8, 4)
    v.set_tab_color("#FF9900")
    v.outline_settings(False, False, True, True)
    v.set_column("B:C", 14, None, {"level": 1})
    v.set_column("D:D", 20, None, {"collapsed": True})
    v.set_column("F:F", None, None, {"hidden": True})
    v.set_row(3, 30, None, {"level": 1, "hidden": True})
    v.set_row(4, None, None, {"collapsed": True})
    v.set_default_row(18)
    s = wb.add_worksheet("Split")
    s.write("A1", "나눔")
    s.split_panes(45, 20, 5, 2)
    s.set_page_view()
    s.set_zoom(60)
    rtl = wb.add_worksheet("RTL")
    rtl.right_to_left()
    rtl.hide_zero()
    rtl.hide_row_col_headers()
    rtl.write("A1", 0)
    rtl.activate()
    rtl.select()
    first = wb.add_worksheet("PageBreak")
    first.set_pagebreak_view()
    first.set_first_sheet()
    first.select()
    first.set_h_pagebreaks([5, 10])
    first.set_v_pagebreaks([3])
    first.write("A1", "break")
    hidden = wb.add_worksheet("Hidden")
    hidden.hide()
    very = wb.add_worksheet("Very")
    very.very_hidden()
    wb.close()


def xw_print(path):
    wb = xlsxwriter.Workbook(path)
    img = io.BytesIO(png())
    p = wb.add_worksheet("Print")
    p.write("A1", "인쇄")
    p.set_landscape()
    p.set_paper(9)
    p.set_margins(0.5, 0.6, 0.8, 0.9)
    p.center_horizontally()
    p.center_vertically()
    p.hide_gridlines(0)
    p.print_row_col_headers()
    p.print_across()
    p.print_black_and_white()
    p.set_start_page(3)
    p.set_print_scale(80)
    p.print_area("A1:F20")
    p.repeat_rows(0, 1)
    p.repeat_columns(0, 0)
    p.set_header("&L&G&C&\"맑은 고딕,굵게\"&14제목 && 부제&R&D", {"image_left": "h.png", "image_data_left": img, "margin": 0.4})
    p.set_footer("&C&P / &N&R&G", {"image_right": "f.png", "image_data_right": io.BytesIO(png(rgb=(10, 90, 200))), "margin": 0.2, "align_with_margins": False, "scale_with_doc": False})
    f = wb.add_worksheet("Fit")
    f.write("A1", 1)
    f.fit_to_pages(1, 0)
    bg = wb.add_worksheet("Background")
    bg.write("A1", 1)
    bg.set_background(io.BytesIO(png(rgb=(240, 240, 200))), is_byte_stream=True)
    wb.close()


def xw_rules(path):
    wb = xlsxwriter.Workbook(path)
    red = wb.add_format({"bg_color": "#FFC7CE", "font_color": "#9C0006"})
    bold = wb.add_format({"bold": True, "border": 1})
    ws = wb.add_worksheet("CF")
    for r in range(20):
        for c in range(20):
            ws.write_number(r, c, (r * 7 + c * 3) % 23 - 5)
    rules = [
        {"type": "cell", "criteria": ">=", "value": 5, "format": red, "stop_if_true": True},
        {"type": "cell", "criteria": "between", "minimum": 1, "maximum": "=$A$1+2", "format": bold},
        {"type": "time_period", "criteria": "last 7 days", "format": red},
        {"type": "time_period", "criteria": "next month", "format": red},
        {"type": "text", "criteria": "containing", "value": "a\"b", "format": red},
        {"type": "text", "criteria": "not containing", "value": "x", "format": red},
        {"type": "text", "criteria": "begins with", "value": "b", "format": red},
        {"type": "text", "criteria": "ends with", "value": "c", "format": red},
        {"type": "average", "criteria": "above", "format": red},
        {"type": "average", "criteria": "2 std dev below", "format": bold},
        {"type": "duplicate", "format": red},
        {"type": "unique", "format": red},
        {"type": "top", "value": 3, "format": red},
        {"type": "bottom", "value": 20, "criteria": "%", "format": red},
        {"type": "blanks", "format": red},
        {"type": "no_errors", "format": red},
        {"type": "formula", "criteria": "=AND($A1>1,B$1<9)", "format": red},
        {"type": "2_color_scale", "min_color": "#FF0000", "max_color": "#00FF00", "min_type": "percent", "min_value": 10},
        {"type": "3_color_scale", "mid_type": "percentile", "mid_value": 40},
        {"type": "data_bar", "bar_color": "#63C384"},
    ]
    for c, rule in enumerate(rules):
        ws.conditional_format(0, c, 19, c, rule)
    x = wb.add_worksheet("CF14")
    for r in range(20):
        for c in range(8):
            x.write_number(r, c, (r * 5 + c) % 17 - 6)
    x.conditional_format("A1:A20", {"type": "data_bar", "data_bar_2010": True, "bar_solid": True, "bar_border_color": "#0000FF", "bar_negative_color": "#FF00FF",
                                    "bar_negative_border_color": "#00FFFF", "bar_axis_position": "middle", "bar_axis_color": "#808080", "bar_direction": "right", "min_type": "num", "min_value": -5, "max_type": "percentile", "max_value": 95})
    x.conditional_format("B1:B20", {"type": "data_bar", "data_bar_2010": True, "bar_only": True, "bar_no_border": True, "bar_axis_position": "none", "bar_negative_color_same": True})
    x.conditional_format("C1:C20", {"type": "icon_set", "icon_style": "3_traffic_lights"})
    x.conditional_format("D1:D20", {"type": "icon_set", "icon_style": "5_ratings", "reverse_icons": True, "icons_only": True,
                                    "icons": [{"criteria": ">", "type": "number", "value": 9}, {"criteria": ">=", "type": "percent", "value": 60}, {"type": "percentile", "value": 40}, {"type": "formula", "value": "=$A$1"}]})
    x.conditional_format("E1:E5", {"type": "cell", "criteria": "=", "value": 3, "format": red, "multi_range": "E1:E5 F7:G9"})
    v = wb.add_worksheet("DV")
    kinds = [
        {"validate": "integer", "criteria": "between", "minimum": 1, "maximum": 10, "input_title": "제목", "input_message": "입력\n안내", "error_title": "오류", "error_message": "1~10", "error_type": "warning"},
        {"validate": "decimal", "criteria": ">", "value": 1.5, "ignore_blank": False, "error_type": "information"},
        {"validate": "list", "source": ["하나", "둘", "a \"b\" & c"], "dropdown": False},
        {"validate": "list", "source": "=$H$1:$H$5"},
        {"validate": "date", "criteria": ">=", "value": datetime.date(2024, 1, 1)},
        {"validate": "time", "criteria": "<", "value": datetime.time(12, 0)},
        {"validate": "length", "criteria": "not between", "minimum": 2, "maximum": 4, "show_input": False, "show_error": False},
        {"validate": "custom", "value": "=ISNUMBER(H1)", "other_cells": [[10, 0, 12, 1]]},
        {"validate": "any", "input_title": "안내만", "input_message": "제한 없음"},
    ]
    for r, k in enumerate(kinds):
        v.data_validation(r, 0, r, 1, k)
    wb.close()


def xw_objects(path):
    wb = xlsxwriter.Workbook(path)
    ws = wb.add_worksheet("Objects")
    img = lambda **k: {"image_data": io.BytesIO(png(40, 30)), **k}
    ws.write("A1", 1)
    ws.insert_image("B2", "a.png", img(description="대체 텍스트 & 설명", x_offset=5, y_offset=7, x_scale=2, y_scale=1.5, object_position=1))
    ws.insert_image("B12", "b.png", img(url="https://example.com/a?b=1&c=2", tip="그림 팁", object_position=3))
    ws.insert_image("E12", "c.png", img(decorative=True, object_position=2))
    ws.insert_textbox("G2", "글 상자\n둘째", {"width": 200, "height": 90, "fill": {"color": "#FFFFCC"}, "line": {"color": "#FF0000", "width": 2, "dash_type": "dash"}, "font": {"bold": True, "size": 14, "color": "#0000FF"},
                                          "align": {"vertical": "middle", "horizontal": "center"}, "description": "설명", "url": "https://example.com/t", "tip": "팁"})
    ws.insert_textbox("G10", "", {"textlink": "=$A$1", "gradient": {"colors": ["#DDEBCF", "#9CB86E", "#156B13"]}, "text_rotation": 90})
    ws.insert_button("B20", {"macro": "say_hello", "caption": "누르기", "width": 120, "height": 40})
    ws.set_comments_author("검토자")
    ws.write_comment("C3", "기본 메모")
    ws.write_comment("C5", "큰 메모\n둘째 줄", {"author": "다른 사람", "x_scale": 2, "y_scale": 1.8, "color": "#CCFFCC", "visible": True, "font_name": "굴림", "font_size": 11, "start_row": 7, "start_col": 6, "x_offset": 9, "y_offset": 4})
    ws.write_url("A3", "https://example.com/?q=1#frag", None, "링크", "말풍선 & 팁")
    ws.write_url("A4", "internal:'다른 시트'!B2:C3", None, "안쪽", "안쪽 팁")
    ws.write_url("A5", "external:c:\\temp\\book.xlsx#Sheet1!A1", None, "파일")
    ws.write_url("A6", "mailto:a@example.com?subject=hi", None, "메일")
    ws.ignore_errors({"number_stored_as_text": "A7:A9 C7", "eval_error": "D7", "formula_differs": "E1:E9", "formula_range": "F1", "formula_unlocked": "G1", "empty_cell_reference": "H1", "list_data_validation": "I1", "calculated_column": "J1", "two_digit_text_year": "K1"})
    for r in (6, 7, 8):
        ws.write_string(r, 0, "007")
    p = wb.add_worksheet("다른 시트")
    p.protect("pw", {"objects": True, "scenarios": True, "format_cells": True, "sort": True, "autofilter": True, "select_locked_cells": False, "pivot_tables": True, "insert_rows": True, "delete_columns": True})
    p.unprotect_range("B2:C3", "편집 범위", "xyz")
    p.unprotect_range("E2 G4:G6")
    p.write("A1", 1)
    t = wb.add_worksheet("Table")
    t.add_table("B2:E6", {"name": "매출", "style": "Table Style Medium 11", "banded_columns": True, "banded_rows": False, "first_column": True, "last_column": True, "total_row": True,
                          "title": "표 제목", "description": "표 설명", "data": [["가", 1, 2, 3], ["나", 4, 5, 6], ["다", 7, 8, 9]],
                          "columns": [{"header": "이름", "total_string": "합계"}, {"header": "값 1", "total_function": "sum"}, {"header": "값[2]", "total_function": "average"}, {"header": "계산", "formula": "=[@[값 1]]*2"}]})
    t.add_table("H2:I4", {"header_row": False, "autofilter": False, "style": None})
    t.add_sparkline("K2", {"range": "Table!C3:E3", "type": "column", "markers": True, "high_point": True, "negative_points": True, "axis": True, "min": 0, "max": "group", "style": 12, "show_hidden": True, "weight": 2.5})
    c = wb.add_chart({"type": "column"})
    c.add_series({"values": "=Table!$C$3:$C$5", "categories": "=Table!$B$3:$B$5"})
    t.insert_chart("K6", c, {"description": "차트 설명", "object_position": 3})
    cs = wb.add_chartsheet("차트 시트")
    c2 = wb.add_chart({"type": "line"})
    c2.add_series({"values": "=Table!$C$3:$C$5"})
    cs.set_chart(c2)
    wb.close()


def xw_cells(path):
    wb = xlsxwriter.Workbook(path, {"use_future_functions": True})
    ws = wb.add_worksheet("Cells")
    for r, text in enumerate(["  앞뒤 빈칸  ", "줄\n바꿈\n", "탭\t사이", "<&>\"'", "_x0041_ 글자", "제어\x07문자", "가" * 3000, "a" * 32767, "=아닌 수식", "'따옴표", "TRUE", "1e5", "😀 이모지", "e\u0301", " "]):
        ws.write_string(r, 0, text)
    for r, x in enumerate([0.1 + 0.2, 1 / 3, 1e-300, 9.99999999999999e307, -0.0, 123456789012345680, 1e15, 4.9e-324, 100, 0.1]):
        ws.write_number(r, 1, x)
    ws.write_boolean("C1", True)
    ws.write_boolean("C2", False)
    for r, (f, v) in enumerate([("=1/0", "#DIV/0!"), ("=NA()", "#N/A"), ("=SQRT(-1)", "#NUM!"), ("=\"a\"+1", "#VALUE!"), ("=NoSuchName", "#NAME?"), ("=#REF!+1", "#REF!"), ("=A1:A2 B1:B2", "#NULL!")]):
        ws.write_formula(r, 3, f, None, v)
    fs = [("=SUM(B1:B3,B5)", 1), ("=IF(B1>0,\"예 \"\"인용\"\"\",\"\")", "예 \"인용\""), ("=B$1*$B1+-B2^2", 0), ("=XLOOKUP(1,B1:B3,B1:B3,\"없음\")", "없음"), ("=TEXTJOIN(\",\",TRUE,A1:A2)", "x"),
          ("=_xlfn.LET(_xlpm.x,1,_xlpm.y,_xlpm.x+1,_xlpm.x*_xlpm.y)", 2), ("=CEILING(B1,2)+GAMMALN(3)", 2), ("=GAMMA.DIST(1,2,3,TRUE)", 1), ("=DAYS(2,1)", 1), ("=_xlfn.WEBSERVICE(\"https://example.com\")", "x"), ("=INDEX((B1:B2,B3),1,1,2)", 1), ("=SUM({1,2;3,4})", 10), ("=Other!A1&'O''Brien 시트'!B2", "ab"), ("=(1+2)*3", 9), ("=IFS(B1>0,1,TRUE,2)", 1), ("=AGGREGATE(9,5,B1:B3)", 1), ("=CONCAT(A1:A2)", "x"),
          ("=SUM(B:B)-SUM(1:1)", 0), ("=B1:B3", 0.3), ("=INDEX(B1:B3,2):B3", 1), ("=ISOWEEKNUM(45000)", 11), ("=FORECAST.LINEAR(1,B1:B2,B2:B3)", 1), ("=nosuchfn(1)", "#NAME?"), ("=\"가\"&\"나\"", "가나"), ("=1=1", True)]
    for r, (f, v) in enumerate(fs):
        ws.write_formula(r, 5, f, None, v)
    ws.write_array_formula("H1:H3", "{=B1:B3*2}", None, 1)
    ws.write_dynamic_array_formula("J1:J3", "=SORT(B1:B3)", None, 1)
    ws.write_dynamic_array_formula("K1", "=SEQUENCE(1)", None, 1)
    ws.write_formula("L1", "=SUM(_xlfn.ANCHORARRAY(J1))", None, 1)
    ws.write_dynamic_array_formula("M1", "=_xlfn.MAP(B1:B2,_xlfn.LAMBDA(_xlpm.v,_xlpm.v+1))", None, 1)
    ws.merge_range("O1:P3", "병합", wb.add_format({"align": "center", "valign": "vcenter", "border": 1}))
    o = wb.add_worksheet("Other")
    o.write("A1", "a")
    b = wb.add_worksheet("O'Brien 시트")
    b.write("B2", "b")
    wb.close()


def xw_chartsheet_first(path):
    """차트 시트가 워크시트 앞과 사이에 있는 파일: 시트 번호가 밀리지 않아야 합니다."""
    wb = xlsxwriter.Workbook(path)
    first = wb.add_chartsheet("차트 1")
    data = wb.add_worksheet("Data")
    second = wb.add_chartsheet("차트 2")
    nxt = wb.add_worksheet("Next")
    for r, (a, b) in enumerate([("이름", "값"), ("가", 3), ("나", 5)]):
        data.write_row(r, 0, [a, b])
        nxt.write_row(r, 0, [a, b])
    for sheet in (first, second):
        c = wb.add_chart({"type": "pie"})
        c.add_series({"values": "=Data!$B$2:$B$3", "categories": "=Data!$A$2:$A$3"})
        sheet.set_chart(c)
    c = wb.add_chart({"type": "column"})
    c.add_series({"values": "=Next!$B$2:$B$3"})
    nxt.insert_chart("D2", c)
    data.autofilter("A1:B3")
    data.data_validation("B2:B3", {"validate": "integer", "criteria": ">", "value": 0})
    data.set_landscape()
    nxt.print_area("A1:B3")
    wb.define_name("Next!Local", "=Next!$B$2")
    data.activate()
    wb.close()


def xw_1904(path):
    wb = xlsxwriter.Workbook(path, {"date_1904": True, "remove_timezone": True})
    d = wb.add_format({"num_format": "yyyy-mm-dd hh:mm"})
    e = wb.add_format({"num_format": "[h]:mm;[Red]-0.00;\"영\";@\" 원\""})
    ws = wb.add_worksheet("Dates")
    ws.write_datetime("A1", DATE, d)
    ws.write_formula("A2", "=A1+1", d, 44000.4)
    ws.write_formula("A3", "=DATE(2024,1,1)", d, 43830)
    ws.write_number("A4", -0.25, e)
    ws.write_formula("A5", "=YEAR(A1)", None, 2024)
    wb.close()


# ------------------------------------------------------------------ openpyxl


def op_book(path):
    from openpyxl.chart import BarChart, Reference
    from openpyxl.comments import Comment
    from openpyxl.formatting.rule import CellIsRule, FormulaRule, IconSetRule
    from openpyxl.packaging.custom import StringProperty
    from openpyxl.styles import Font, NamedStyle, PatternFill, Protection
    from openpyxl.workbook.defined_name import DefinedName
    from openpyxl.workbook.protection import WorkbookProtection
    from openpyxl.worksheet.dimensions import ColumnDimension
    from openpyxl.worksheet.pagebreak import Break
    from openpyxl.worksheet.protection import SheetProtection
    from openpyxl.worksheet.scenario import InputCells, Scenario

    wb = openpyxl.Workbook()
    wb.properties.creator = "만든 이"
    wb.properties.lastModifiedBy = "고친 이"
    wb.properties.title = "openpyxl 문서"
    wb.properties.revision = "7"
    wb.properties.version = "1.2"
    wb.properties.language = "ko-KR"
    wb.properties.identifier = "ID-1"
    wb.properties.lastPrinted = DATE
    wb.properties.created = DATE
    wb.properties.modified = DATE
    wb.custom_doc_props.append(StringProperty(name="부서", value="재무"))
    wb.calculation.iterate = True
    wb.calculation.iterateCount = 50
    wb.calculation.iterateDelta = 0.01
    wb.calculation.fullPrecision = False
    wb.calculation.calcMode = "autoNoTable"
    wb.calculation.refMode = "R1C1"
    wb.calculation.calcOnSave = False
    wb.calculation.concurrentCalc = False
    wb.security = WorkbookProtection(workbookPassword="83AF", lockStructure=True)
    wb.views[0].firstSheet = 1
    wb.views[0].showSheetTabs = False
    wb.views[0].showHorizontalScroll = False
    wb.views[0].tabRatio = 300
    ws = wb.active
    ws.title = "Data"
    wb.create_sheet("Second")
    wb.active = 1
    for r in range(1, 21):
        ws.append([r, r * 2, f"행 {r}"])
    names = [("GLOBAL", "Data!$A$1:$A$5", {}), ("HiddenName", "Data!$B$1", {"hidden": True}), ("Commented", "Data!$B$2", {"comment": "이름 설명", "description": "desc", "customMenu": "cm"}),
             ("Fn", "SUM(Data!$A$1:$A$3)", {"function": None}), ("Const", "\"글자\"", {}), ("Rel", "Data!A1", {}), ("Multi", "Data!$A$1:$A$2,Data!$C$1:$C$2", {}), ("Broken", "#REF!$A$1", {})]
    for n, t, a in names:
        wb.defined_names[n] = DefinedName(n, attr_text=t, **a)
    ws.defined_names["GLOBAL"] = DefinedName("GLOBAL", attr_text="Data!$C$1")
    ws.defined_names["LocalHidden"] = DefinedName("LocalHidden", attr_text="Data!$C$2", hidden=True)
    ws.sheet_properties.codeName = "DataCode"
    ws.sheet_properties.filterMode = False
    ws.sheet_properties.published = False
    ws.sheet_properties.syncHorizontal = True
    ws.sheet_properties.enableFormatConditionsCalculation = False
    ws.sheet_properties.outlinePr.summaryBelow = False
    ws.sheet_properties.pageSetUpPr = openpyxl.worksheet.properties.PageSetupProperties(autoPageBreaks=False, fitToPage=True)
    ws.sheet_format.baseColWidth = 12
    ws.sheet_format.defaultColWidth = 11.5
    ws.sheet_format.defaultRowHeight = 20
    ws.sheet_format.customHeight = True
    ws.sheet_format.zeroHeight = False
    ws.sheet_format.thickBottom = True
    v = ws.sheet_view
    v.showFormulas = True
    v.showRuler = False
    v.showOutlineSymbols = False
    v.defaultGridColor = False
    v.colorId = 12
    v.zoomScale = 90
    v.zoomScaleNormal = 90
    v.zoomScalePageLayoutView = 70
    v.zoomScaleSheetLayoutView = 65
    v.topLeftCell = "B5"
    v.selection[0].activeCell = "C7"
    v.selection[0].sqref = "C7 E9:F10"
    ws.column_dimensions["A"] = ColumnDimension(ws, index="A", width=22.7109375, bestFit=True, customWidth=True)
    ws.column_dimensions["E"] = ColumnDimension(ws, index="E", width=9, collapsed=True)
    ws.row_dimensions[3].height = 33.75
    ws.row_dimensions[4].thickTop = True
    ws.row_dimensions[4].thickBot = True
    ws.page_setup.paperSize = 8
    ws.page_setup.orientation = "landscape"
    ws.page_setup.horizontalDpi = 600
    ws.page_setup.verticalDpi = 300
    ws.page_setup.copies = 3
    ws.page_setup.draft = True
    ws.page_setup.cellComments = "atEnd"
    ws.page_setup.errors = "dash"
    ws.page_setup.pageOrder = "overThenDown"
    ws.page_setup.useFirstPageNumber = True
    ws.page_setup.firstPageNumber = 5
    ws.page_setup.fitToHeight = 0
    ws.print_options.gridLines = True
    ws.print_options.headings = True
    ws.print_options.horizontalCentered = True
    ws.oddHeader.center.text = "홀수 &A"
    ws.evenHeader.left.text = "짝수"
    ws.firstFooter.right.text = "첫 쪽"
    ws.HeaderFooter.differentOddEven = True
    ws.HeaderFooter.differentFirst = True
    ws.print_title_rows = "1:2"
    ws.print_area = "A1:C10"
    ws.row_breaks.append(Break(id=8))
    ws.col_breaks.append(Break(id=2))
    ws.protection = SheetProtection(sheet=True, password="CC1A", sort=False, formatCells=False)
    ws["A1"].protection = Protection(locked=False, hidden=True)
    ws["A2"].comment = Comment("크기 있는 메모", "작성자", height=150, width=320)
    ws["C3"].hyperlink = "https://example.com/x"
    ws["C3"].hyperlink.tooltip = "도움말"
    ws["C3"].hyperlink.display = "표시 글자"
    ns = NamedStyle(name="내 스타일", font=Font(bold=True, color="FF112233"), fill=PatternFill("solid", fgColor="FFEEDDCC"), number_format="0.000")
    wb.add_named_style(ns)
    ws["B4"].style = "내 스타일"
    ws["B5"].style = "Good"
    ws["B6"].style = "Percent"
    ws["B7"].quotePrefix = True
    ws.conditional_formatting.add("A1:A20", CellIsRule(operator="greaterThan", formula=["10"], font=Font(color="FFFF0000")))
    ws.conditional_formatting.add("B1:B20", FormulaRule(formula=["MOD(ROW(),2)=0"], fill=PatternFill(bgColor="FFDDDDDD")))
    ws.conditional_formatting.add("C1:C20", IconSetRule("4Arrows", "percent", [0, 25, 50, 75], showValue=False, percent=None, reverse=True))
    ws.scenarios.scenario = [Scenario(name="최선", user="나", comment="메모", locked=True, inputCells=[InputCells(r="A1", val="10")])]
    ws.auto_filter.ref = "A1:C20"
    ws.auto_filter.add_filter_column(0, ["1", "2"], blank=True)
    ws.auto_filter.add_sort_condition("B1:B20", descending=True)
    ch = BarChart()
    ch.add_data(Reference(ws, min_col=2, min_row=1, max_row=5))
    ws.add_chart(ch, "F2")
    wb["Second"].sheet_state = "visible"
    wb.save(path)


# ------------------------------------------------------------------ 손으로 넣는 파트


class Pkg:
    def __init__(self, path):
        z = zipfile.ZipFile(path)
        self.parts = {n: z.read(n) for n in z.namelist() if not n.endswith("/")}

    def text(self, name):
        return self.parts[name].decode("utf-8")

    def sub(self, name, old, new, count=1):
        t = self.text(name)
        if old not in t:
            raise SystemExit(f"{name}: {old!r} 없음")
        self.parts[name] = t.replace(old, new, count).encode("utf-8")

    def add(self, name, data, content_type=None):
        self.parts[name] = data if isinstance(data, bytes) else data.encode("utf-8")
        if content_type:
            self.sub("[Content_Types].xml", "</Types>", f'<Override PartName="/{name}" ContentType="{content_type}"/></Types>')

    def default(self, ext, content_type):
        if f'Extension="{ext}"' not in self.text("[Content_Types].xml"):
            self.sub("[Content_Types].xml", "<Default ", f'<Default Extension="{ext}" ContentType="{content_type}"/><Default ')

    def rel(self, owner, rid, rtype, target, external=False):
        d, _, f = owner.rpartition("/")
        name = f"{d}/_rels/{f}.rels" if d else f"_rels/{f}.rels"
        if name not in self.parts:
            self.parts[name] = b'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>'
        mode = ' TargetMode="External"' if external else ""
        self.sub(name, "</Relationships>", f'<Relationship Id="{rid}" Type="{rtype}" Target="{target}"{mode}/></Relationships>')

    def save(self, path):
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
            for n, data in self.parts.items():
                z.writestr(zipfile.ZipInfo(n, (2024, 1, 1, 0, 0, 0)), data, zipfile.ZIP_DEFLATED)


def base(tmp, sheets=("One", "Two"), comments=False):
    p = tmp / "base.xlsx"
    wb = xlsxwriter.Workbook(p)
    wb.set_properties({"created": DATE})
    bold = wb.add_format({"bold": True})
    for n in sheets:
        ws = wb.add_worksheet(n)
        for r in range(10):
            for c in range(5):
                ws.write_number(r, c, r + c)
        ws.write_string("A12", "漢字", bold)
        if comments and n == sheets[0]:
            ws.write_comment("B2", "tc", {"author": "tc={11111111-2222-4333-8444-555555555555}"})
    wb.close()
    return Pkg(p)


S1 = "xl/worksheets/sheet1.xml"
WB = "xl/workbook.xml"
X14 = 'xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"'
XM = 'xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"'


def hand_sheet(path, tmp):
    """시트·통합 문서·스타일 파트 안의 드문 요소와 확장."""
    p = base(tmp)
    p.sub(S1, "<dimension", '<sheetPr codeName="Sheet1" transitionEvaluation="1"><tabColor theme="5" tint="0.39997558519241921"/><outlinePr applyStyles="1" summaryBelow="0" summaryRight="0"/><pageSetUpPr autoPageBreaks="0"/></sheetPr><dimension')
    t = p.text(S1)
    t = re.sub(r"<sheetViews>.*</sheetViews>",
               '<sheetViews><sheetView tabSelected="1" zoomScale="130" zoomScaleNormal="130" workbookViewId="0"><pane xSplit="2" ySplit="3" topLeftCell="D8" activePane="bottomRight" state="frozenSplit"/>'
               '<selection pane="topRight" activeCell="D1" sqref="D1"/><selection pane="bottomLeft" activeCell="A8" sqref="A8"/><selection pane="bottomRight" activeCell="E9" activeCellId="1" sqref="C5 E9:F10"/>'
               '<extLst><ext uri="{11111111-0000-4000-8000-000000000001}" xmlns:u="urn:example:unknown"><u:view kind="1"/></ext></extLst></sheetView></sheetViews>', t)
    t = re.sub(r"<sheetFormatPr[^>]*/>", '<sheetFormatPr baseColWidth="10" defaultColWidth="9.5" defaultRowHeight="16.5" customHeight="1" thickTop="1" outlineLevelRow="1" outlineLevelCol="1"/>'
               '<cols><col min="2" max="2" width="15.5" bestFit="1" customWidth="1" phonetic="1"/><col min="3" max="4" width="9.5" outlineLevel="1"/><col min="5" max="5" width="9.5" collapsed="1"/></cols>', t)
    t = t.replace('<row r="5"', '<row r="5" ph="1" outlineLevel="1"').replace('<row r="6"', '<row r="6" collapsed="1"')
    t = t.replace("</sheetData>", '<row r="13"><c r="A13" t="inlineStr"><is><t xml:space="preserve"> 인라인 </t></is></c><c r="B13" t="d"><v>2024-05-01T09:30:00</v></c><c r="C13" ph="1"><v>5</v></c>'
                  '<c r="D13"><f ca="1">RAND()</f><v>0.5</v></c><c r="E13" t="e"><v>#N/A</v></c><c r="F13"><f>A1+B1</f><v>1</v></c></row>'
                  '<row r="14"><c r="A14"><f t="shared" ref="A14:D14" si="0">SUM(A1:A$3)*$A$1</f><v>0</v></c><c r="B14"><f t="shared" si="0"/><v>0</v></c><c r="C14"><f t="shared" si="0"/><v>0</v></c><c r="D14"><f t="shared" si="0"/><v>0</v></c></row></sheetData>'
                  '<sheetCalcPr fullCalcOnLoad="1"/>'
                  '<sheetProtection algorithmName="SHA-512" hashValue="kNDk5MqxC7mUI1Rz6QoZ0vC3yOqQpWqZkq0E0hQ2n8m8jVb1u2iE8k0F2m6o3yXzQq1uZ0m1m1m1m1m1m1m1mQ==" saltValue="AAAAAAAAAAAAAAAAAAAAAA==" spinCount="100000" sheet="1" objects="1" scenarios="1" formatCells="0"/>'
                  '<protectedRanges><protectedRange algorithmName="SHA-512" hashValue="kNDk5MqxC7mUI1Rz6QoZ0vC3yOqQpWqZkq0E0hQ2n8m8jVb1u2iE8k0F2m6o3yXzQq1uZ0m1m1m1m1m1m1m1mQ==" saltValue="AAAAAAAAAAAAAAAAAAAAAA==" spinCount="100000" sqref="B2:C3" name="범위1" securityDescriptor="O:WDG:WDD:(A;;CC;;;WD)"/><protectedRange sqref="E1" name="범위2"/></protectedRanges>'
                  '<autoFilter ref="A1:E10"><filterColumn colId="1" hiddenButton="1"><customFilters and="1"><customFilter operator="greaterThan" val="2"/><customFilter operator="lessThan" val="8"/></customFilters></filterColumn><filterColumn colId="2"><top10 percent="1" val="10" filterVal="9"/></filterColumn><filterColumn colId="3"><dynamicFilter type="aboveAverage" val="4.5"/></filterColumn></autoFilter>'
                  '<dataConsolidate function="average" topLabels="1" link="1"><dataRefs count="1"><dataRef ref="A1:B3" sheet="Two"/></dataRefs></dataConsolidate>'
                  '<customSheetViews><customSheetView guid="{AAAAAAAA-0000-4000-8000-000000000001}" scale="70" showGridLines="0" hiddenColumns="1"><selection activeCell="B2" sqref="B2"/><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></customSheetView></customSheetViews>'
                  '<phoneticPr fontId="1" type="fullwidthKatakana" alignment="center"/>')
    tail = (
        '<dataValidations count="1" disablePrompts="1" xWindow="100" yWindow="200"><dataValidation type="list" imeMode="hiragana" allowBlank="1" showInputMessage="1" showErrorMessage="1" sqref="D2:D4"><formula1>"a,b"</formula1></dataValidation></dataValidations>'
        '<pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/><pageSetup paperSize="9" orientation="portrait" blackAndWhite="1" paperHeight="297mm" paperWidth="210mm" r:id="rIdPrn"/>'
        '<rowBreaks count="2" manualBreakCount="1"><brk id="4" max="16383" man="1"/><brk id="7" min="1" max="3" pt="1"/></rowBreaks>'
        '<cellWatches><cellWatch r="F13"/></cellWatches><ignoredErrors><ignoredError sqref="A1:A3" evalError="1" numberStoredAsText="1"/></ignoredErrors>'
        '<smartTags><cellSmartTags r="A1"><cellSmartTag type="0"/></cellSmartTags></smartTags>'
        '<extLst>'
        f'<ext uri="{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}" {X14}><x14:conditionalFormattings>'
        f'<x14:conditionalFormatting {XM}><x14:cfRule type="iconSet" priority="21" id="{{AAAAAAAA-1111-4000-8000-000000000001}}"><x14:iconSet iconSet="3Triangles" custom="1"><x14:cfvo type="percent"><xm:f>0</xm:f></x14:cfvo><x14:cfvo type="num"><xm:f>Two!$A$1</xm:f></x14:cfvo><x14:cfvo type="percent"><xm:f>67</xm:f></x14:cfvo><x14:cfIcon iconSet="NoIcons" iconId="0"/><x14:cfIcon iconSet="3Flags" iconId="1"/><x14:cfIcon iconSet="4Rating" iconId="3"/></x14:iconSet></x14:cfRule><xm:sqref>A1:A10</xm:sqref></x14:conditionalFormatting>'
        f'<x14:conditionalFormatting {XM}><x14:cfRule type="expression" priority="22" id="{{AAAAAAAA-1111-4000-8000-000000000002}}"><xm:f>Two!$A$1&gt;3</xm:f><x14:dxf><font><b/><color rgb="FFFF0000"/></font><fill><patternFill><bgColor rgb="FFFFFF00"/></patternFill></fill></x14:dxf></x14:cfRule><xm:sqref>B1:B10</xm:sqref></x14:conditionalFormatting>'
        '</x14:conditionalFormattings></ext>'
        f'<ext uri="{{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}}" {X14}><x14:dataValidations count="1" {XM}><x14:dataValidation type="list" allowBlank="1" showInputMessage="1" showErrorMessage="1" errorStyle="warning" promptTitle="다른 시트" prompt="목록"><x14:formula1><xm:f>Two!$A$1:$A$5</xm:f></x14:formula1><xm:sqref>E2:E6</xm:sqref></x14:dataValidation></x14:dataValidations></ext>'
        f'<ext uri="{{FC87AEE6-9EDD-4A0A-B7FB-166176984837}}" {X14}><x14:protectedRanges><x14:protectedRange name="x14범위"><xm:sqref {XM}>B9</xm:sqref></x14:protectedRange></x14:protectedRanges></ext>'
        f'<ext uri="{{01252117-D84E-4E92-8308-4BE1C098FCBB}}" {X14}><x14:ignoredErrors><x14:ignoredError numberStoredAsText="1"><xm:sqref {XM}>C1:C2</xm:sqref></x14:ignoredError></x14:ignoredErrors></ext>'
        '<ext uri="{11111111-0000-4000-8000-000000000002}" xmlns:u="urn:example:unknown"><u:sheetNote text="보존"/></ext></extLst></worksheet>')
    t = t[: t.rindex("<pageMargins")] + tail
    p.parts[S1] = t.encode("utf-8")
    p.default("bin", "application/vnd.openxmlformats-officedocument.spreadsheetml.printerSettings")
    p.add("xl/printerSettings/printerSettings1.bin", b"PRINTER\0" * 8)
    p.rel(S1, "rIdPrn", R + "/printerSettings", "../printerSettings/printerSettings1.bin")
    # 통합 문서
    t = p.text(WB)
    t = re.sub(r"<fileVersion[^>]*/><workbookPr[^>]*/>", '<fileVersion appName="xl" lastEdited="7" lowestEdited="7" rupBuild="22228" codeName="{12345678-1234-4234-8234-123456789012}"/><fileSharing readOnlyRecommended="1" userName="공유"/>'
               '<workbookPr codeName="ThisWorkbook" filterPrivacy="1" showObjects="placeholders" backupFile="1" hidePivotFieldList="1" defaultThemeVersion="166925" saveExternalLinkValues="0" updateLinks="always"/>', t)
    t = re.sub(r"<workbookView[^>]*/>", '<workbookView xWindow="120" yWindow="90" windowWidth="20000" windowHeight="9000" tabRatio="700" firstSheet="0" activeTab="1" autoFilterDateGrouping="0" minimized="0"/><workbookView xWindow="500" yWindow="500" windowWidth="9000" windowHeight="9000"/>', t)
    t = re.sub(r"<calcPr[^>]*/>", '<definedNames><definedName name="_xlnm.Print_Area" localSheetId="1">Two!$A$1:$B$3,Two!$D$1:$E$5</definedName><definedName name="Doc" comment="설명" localSheetId="1">One!$A$1</definedName><definedName name="xlmacro" function="1" hidden="1" xlm="1">#N/A</definedName></definedNames>'
               '<calcPr calcId="191029" calcMode="manual" fullCalcOnLoad="1" fullPrecision="0" calcCompleted="0" forceFullCalc="1"/><oleSize ref="A1:C3"/>'
               '<customWorkbookViews><customWorkbookView name="내 보기" guid="{AAAAAAAA-0000-4000-8000-000000000001}" includePrintSettings="0" xWindow="10" yWindow="10" windowWidth="800" windowHeight="600" activeSheetId="1"/></customWorkbookViews>'
               '<fileRecoveryPr repairLoad="0" autoRecover="0"/>'
               '<extLst><ext uri="{140A7094-0E35-4892-8432-C4D2E57EDEB5}" xmlns:x15="http://schemas.microsoft.com/office/spreadsheetml/2010/11/main"><x15:workbookPr chartTrackingRefBase="1"/></ext>'
               '<ext uri="{11111111-0000-4000-8000-000000000003}" xmlns:u="urn:example:unknown"><u:bookNote text="보존"/></ext></extLst>', t)
    p.parts[WB] = t.encode("utf-8")
    # 후리가나
    p.sub("xl/sharedStrings.xml", "<t>漢字</t>", '<t>漢字</t><rPh sb="0" eb="1"><t>カン</t></rPh><rPh sb="1" eb="2"><t>ジ</t></rPh><phoneticPr fontId="1" type="Hiragana" alignment="left"/>')
    # 스타일
    t = p.text("xl/styles.xml")
    t = re.sub(r'<dxfs count="0"/>', '<dxfs count="3"><dxf><font><b/><color theme="0"/></font><fill><patternFill patternType="solid"><fgColor theme="4"/><bgColor theme="4"/></patternFill></fill></dxf>'
               '<dxf><border><left style="thin"><color theme="4"/></left><vertical style="thin"><color theme="4"/></vertical><horizontal style="thin"><color theme="4"/></horizontal></border></dxf><dxf><fill><patternFill><bgColor rgb="FFDDEEFF"/></patternFill></fill></dxf></dxfs>', t)
    t = re.sub(r"<tableStyles[^>]*/>", '<tableStyles count="2" defaultTableStyle="내 표" defaultPivotStyle="PivotStyleLight16"><tableStyle name="내 표" pivot="0" count="3"><tableStyleElement type="wholeTable" dxfId="1"/><tableStyleElement type="headerRow" dxfId="0"/><tableStyleElement type="firstRowStripe" size="2" dxfId="2"/></tableStyle>'
               '<tableStyle name="내 슬라이서" pivot="0" table="0" count="1"><tableStyleElement type="wholeTable" dxfId="2"/></tableStyle></tableStyles><colors><mruColors><color rgb="FF123456"/></mruColors></colors>'
               f'<extLst><ext uri="{{EB79DEF2-80B8-43e5-95BD-54CBDDF9020C}}" {X14}><x14:slicerStyles defaultSlicerStyle="SlicerStyleLight1"/></ext><ext uri="{{11111111-0000-4000-8000-000000000004}}" xmlns:u="urn:example:unknown"><u:styleNote text="보존"/></ext></extLst>', t)
    t = t.replace('<cellStyle name="Normal" xfId="0" builtinId="0"/>', '<cellStyle name="Normal" xfId="0" builtinId="0" customBuiltin="1"/>')
    p.parts["xl/styles.xml"] = t.encode("utf-8")
    # 표준과 다른 테마
    p.sub("xl/theme/theme1.xml", 'name="Office Theme"', 'name="회사 테마"')
    p.parts["xl/theme/theme1.xml"] = re.sub(r"<a:accent1>.*?</a:accent1>", '<a:accent1><a:srgbClr val="AA3311"/></a:accent1>', re.sub(r'(<a:majorFont><a:latin typeface=")[^"]*', r"\1Georgia", p.text("xl/theme/theme1.xml"))).encode("utf-8")
    p.save(path)


def hand_parts(path, tmp):
    """따로 있는 파트: 외부 연결, 사용자 지정 XML, 스레드 댓글, 도형, 양식 컨트롤, 연결, 알 수 없는 파트."""
    p = base(tmp, comments=True)
    ns = f'xmlns="{MAIN}" xmlns:r="{R}"'
    # 외부 통합 문서 연결
    p.add("xl/externalLinks/externalLink1.xml", f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<externalLink {ns}><externalBook r:id="rId1"><sheetNames><sheetName val="원본"/></sheetNames><definedNames><definedName name="외부이름" refersTo="=\'원본\'!$A$1"/></definedNames><sheetDataSet><sheetData sheetId="0"><row r="1"><cell r="A1"><v>42</v></cell></row></sheetData></sheetDataSet></externalBook></externalLink>',
          "application/vnd.openxmlformats-officedocument.spreadsheetml.externalLink+xml")
    p.rel("xl/externalLinks/externalLink1.xml", "rId1", R + "/externalLinkPath", "file:///C:/data/book.xlsx", True)
    p.rel(WB, "rIdExt", R + "/externalLink", "externalLinks/externalLink1.xml")
    p.sub(WB, "</sheets>", '</sheets><externalReferences><externalReference r:id="rIdExt"/></externalReferences><definedNames><definedName name="Ext">[1]원본!$A$1</definedName></definedNames>')
    p.sub(S1, "</sheetData>", '<row r="13"><c r="A13"><f>[1]원본!$A$1*2</f><v>84</v></c></row></sheetData>')
    # 사용자 지정 XML과 XML 매핑
    p.add("customXml/item1.xml", '<?xml version="1.0" encoding="UTF-8"?><주문 xmlns="urn:example:order"><번호>7</번호></주문>')
    p.add("customXml/itemProps1.xml", '<?xml version="1.0" encoding="UTF-8" standalone="no"?><ds:datastoreItem ds:itemID="{ABCDEF01-0000-4000-8000-000000000001}" xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml"><ds:schemaRefs><ds:schemaRef ds:uri="urn:example:order"/></ds:schemaRefs></ds:datastoreItem>',
          "application/vnd.openxmlformats-officedocument.customXmlProperties+xml")
    p.rel("customXml/item1.xml", "rId1", R + "/customXmlProps", "itemProps1.xml")
    p.rel(WB, "rIdCx", R + "/customXml", "../customXml/item1.xml")
    p.add("xl/xmlMaps.xml", f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<MapInfo xmlns="{MAIN}" SelectionNamespaces=""><Schema ID="Schema1"><xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema"><xsd:element name="a" type="xsd:string"/></xsd:schema></Schema><Map ID="1" Name="a_매핑" RootElement="a" SchemaID="Schema1" ShowImportExportValidationErrors="false" AutoFit="true" Append="false" PreserveSortAFLayout="true" PreserveFormat="true"/></MapInfo>', "application/xml")
    p.rel(WB, "rIdMap", R + "/xmlMaps", "xmlMaps.xml")
    # 데이터 연결
    p.add("xl/connections.xml", f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<connections xmlns="{MAIN}"><connection id="1" name="원장 연결" description="설명" type="1" refreshedVersion="6" background="1" saveData="1"><dbPr connection="DSN=sample" command="SELECT 1"/></connection></connections>', "application/vnd.openxmlformats-officedocument.spreadsheetml.connections+xml")
    p.rel(WB, "rIdConn", R + "/connections", "connections.xml")
    # 스레드 댓글
    p.add("xl/threadedComments/threadedComment1.xml", '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<ThreadedComments xmlns="http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments"><threadedComment ref="B2" dT="2024-05-01T00:00:00.00" personId="{99999999-0000-4000-8000-000000000001}" id="{11111111-2222-4333-8444-555555555555}"><text>스레드</text></threadedComment><threadedComment ref="B2" dT="2024-05-01T01:00:00.00" personId="{99999999-0000-4000-8000-000000000001}" id="{11111111-2222-4333-8444-555555555556}" parentId="{11111111-2222-4333-8444-555555555555}"><text>답글</text></threadedComment></ThreadedComments>', "application/vnd.ms-excel.threadedcomments+xml")
    p.rel(S1, "rIdTc", "http://schemas.microsoft.com/office/2017/10/relationships/threadedComment", "../threadedComments/threadedComment1.xml")
    p.add("xl/persons/person.xml", '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<personList xmlns="http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments"><person displayName="사람" id="{99999999-0000-4000-8000-000000000001}" userId="u1" providerId="None"/></personList>', "application/vnd.ms-excel.person+xml")
    p.rel(WB, "rIdPer", "http://schemas.microsoft.com/office/2017/10/relationships/person", "persons/person.xml")
    # 도형: 자르기·효과가 있는 그림, 묶은 도형, 연결선, SmartArt처럼 모르는 그래픽, 잉크, 절대 위치
    x = 'xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" ' + f'xmlns:r="{R}"'
    m = lambda c, r, c2, r2: f"<xdr:from><xdr:col>{c}</xdr:col><xdr:colOff>9525</xdr:colOff><xdr:row>{r}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>{c2}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{r2}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>"
    xf = lambda off, ext: f'<a:xfrm><a:off x="{off}" y="{off}"/><a:ext cx="{ext}" cy="{ext}"/></a:xfrm>'
    sp = lambda i, name, off, extra="", text="": (f'<xdr:sp macro="" textlink=""><xdr:nvSpPr><xdr:cNvPr id="{i}" name="{name}" descr="{name} 설명"/><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr>{xf(off, 600000)}<a:prstGeom prst="star5"><a:avLst><a:gd name="adj" fmla="val 30000"/></a:avLst></a:prstGeom><a:solidFill><a:schemeClr val="accent2"><a:lumMod val="60000"/></a:schemeClr></a:solidFill>{extra}</xdr:spPr>'
                                                  f'<xdr:style><a:lnRef idx="2"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></xdr:style><xdr:txBody><a:bodyPr vertOverflow="clip" anchor="ctr"/><a:lstStyle/><a:p><a:pPr algn="r"/><a:r><a:rPr lang="ko-KR" sz="1400" b="1"/><a:t>{text or name}</a:t></a:r><a:r><a:rPr lang="ko-KR" i="1"/><a:t> 둘째</a:t></a:r></a:p></xdr:txBody></xdr:sp>')
    pic = ('<xdr:pic><xdr:nvPicPr><xdr:cNvPr id="2" name="그림 1" descr="잘린 그림" title="제목"><a:hlinkClick r:id="rIdLink" tooltip="팁"/></xdr:cNvPr><xdr:cNvPicPr><a:picLocks noChangeAspect="1"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="rIdImg" cstate="print"><a:lum bright="20000"/></a:blip><a:srcRect l="10000" t="5000" r="20000" b="15000"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill>'
           '<xdr:spPr><a:xfrm rot="900000" flipH="1"><a:off x="0" y="0"/><a:ext cx="900000" cy="600000"/></a:xfrm><a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom><a:ln w="25400"><a:solidFill><a:srgbClr val="00AA00"/></a:solidFill></a:ln><a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000"><a:prstClr val="black"><a:alpha val="40000"/></a:prstClr></a:outerShdw></a:effectLst></xdr:spPr></xdr:pic>')
    group = (f'<xdr:grpSp><xdr:nvGrpSpPr><xdr:cNvPr id="10" name="묶음"/><xdr:cNvGrpSpPr/></xdr:nvGrpSpPr><xdr:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1500000" cy="1500000"/><a:chOff x="0" y="0"/><a:chExt cx="1500000" cy="1500000"/></a:xfrm></xdr:grpSpPr>{sp(11, "별 1", 0)}{sp(12, "별 2", 700000)}</xdr:grpSp>')
    cxn = f'<xdr:cxnSp macro=""><xdr:nvCxnSpPr><xdr:cNvPr id="14" name="연결선"/><xdr:cNvCxnSpPr><a:stCxn id="3" idx="1"/></xdr:cNvCxnSpPr></xdr:nvCxnSpPr><xdr:spPr>{xf(0, 500000)}<a:prstGeom prst="bentConnector3"><a:avLst/></a:prstGeom><a:ln w="12700"><a:tailEnd type="triangle"/></a:ln></xdr:spPr></xdr:cxnSp>'
    frame = '<xdr:graphicFrame macro=""><xdr:nvGraphicFramePr><xdr:cNvPr id="15" name="모르는 그래픽"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="urn:example:graphic"><u:thing xmlns:u="urn:example:unknown" r:id="rIdThing"/></a:graphicData></a:graphic></xdr:graphicFrame>'
    anchors = (f'<xdr:twoCellAnchor editAs="absolute">{m(6, 1, 8, 6)}{pic}<xdr:clientData fLocksWithSheet="0"/></xdr:twoCellAnchor>'
               f'<xdr:twoCellAnchor editAs="oneCell">{m(6, 8, 8, 12)}{sp(3, "혼자", 0, "<a:effectLst><a:glow rad=&quot;63500&quot;><a:srgbClr val=&quot;FF0000&quot;/></a:glow></a:effectLst>".replace("&quot;", chr(34)))}<xdr:clientData/></xdr:twoCellAnchor>'
               f'<xdr:twoCellAnchor>{m(9, 1, 12, 8)}{group}<xdr:clientData/></xdr:twoCellAnchor>'
               f'<xdr:twoCellAnchor>{m(9, 9, 12, 12)}{cxn}<xdr:clientData/></xdr:twoCellAnchor>'
               f'<xdr:twoCellAnchor>{m(13, 1, 15, 5)}{frame}<xdr:clientData/></xdr:twoCellAnchor>'
               f'<xdr:absoluteAnchor><xdr:pos x="100000" y="4000000"/><xdr:ext cx="700000" cy="700000"/>{sp(16, "고정", 0)}<xdr:clientData/></xdr:absoluteAnchor>')
    p.add("xl/drawings/drawing1.xml", f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<xdr:wsDr {x}>{anchors}</xdr:wsDr>', "application/vnd.openxmlformats-officedocument.drawing+xml")
    p.default("png", "image/png")
    p.default("bin", "application/vnd.openxmlformats-officedocument.oleObject")
    p.add("xl/media/image1.png", png(60, 40))
    p.rel("xl/drawings/drawing1.xml", "rIdImg", R + "/image", "../media/image1.png")
    p.rel("xl/drawings/drawing1.xml", "rIdLink", R + "/hyperlink", "https://example.com/pic", True)
    p.add("xl/things/thing1.xml", '<?xml version="1.0"?><u:thing xmlns:u="urn:example:unknown">자료</u:thing>', "application/vnd.example.thing+xml")
    p.rel("xl/drawings/drawing1.xml", "rIdThing", "urn:example:rel/thing", "../things/thing1.xml")
    p.rel(S1, "rIdDr", R + "/drawing", "../drawings/drawing1.xml")
    # 양식 컨트롤(VML + ctrlProp)과 OLE 개체. 메모의 VML에 함께 들어갑니다.
    vml = next(n for n in p.parts if n.endswith(".vml"))
    p.sub(vml, "</xml>", '<v:shapetype id="_x0000_t201" coordsize="21600,21600" o:spt="201" path="m,l,21600r21600,l21600,xe"><v:stroke joinstyle="miter"/></v:shapetype><v:shape id="_x0000_s1030" type="#_x0000_t201" style="position:absolute;margin-left:10pt;margin-top:200pt;width:90pt;height:18pt;z-index:5" filled="f" stroked="f"><v:textbox><div>확인</div></v:textbox>'
          '<x:ClientData ObjectType="Checkbox"><x:Anchor>1, 0, 14, 0, 3, 0, 15, 0</x:Anchor><x:AutoFill>False</x:AutoFill><x:Checked>1</x:Checked><x:FmlaLink>$E$1</x:FmlaLink></x:ClientData></v:shape></xml>')
    p.add("xl/ctrlProps/ctrlProp1.xml", '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<formControlPr xmlns="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" objectType="CheckBox" checked="Checked" fmlaLink="$E$1" lockText="1" noThreeD="1"/>', "application/vnd.ms-excel.controlproperties+xml")
    p.rel(S1, "rIdCtl", R + "/ctrlProp", "../ctrlProps/ctrlProp1.xml")
    p.add("xl/embeddings/oleObject1.bin", b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + b"\0" * 64)
    p.rel(S1, "rIdOle", R + "/oleObject", "../embeddings/oleObject1.bin")
    mc = "http://schemas.openxmlformats.org/markup-compatibility/2006"
    ctl = (f'<mc:AlternateContent xmlns:mc="{mc}"><mc:Choice Requires="x14" {X14}><controls><mc:AlternateContent xmlns:mc="{mc}"><mc:Choice Requires="x14"><control shapeId="1030" r:id="rIdCtl" name="확인란 1"><controlPr defaultSize="0" autoFill="0" autoLine="0" autoPict="0"><anchor moveWithCells="1"><from><xdr:col xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">1</xdr:col><xdr:colOff xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">0</xdr:colOff><xdr:row xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">14</xdr:row><xdr:rowOff xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">0</xdr:rowOff></from>'
           '<to><xdr:col xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">3</xdr:col><xdr:colOff xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">0</xdr:colOff><xdr:row xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">15</xdr:row><xdr:rowOff xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">0</xdr:rowOff></to></anchor></controlPr></control></mc:Choice></mc:AlternateContent></controls></mc:Choice></mc:AlternateContent>')
    t = p.text(S1)
    old = re.search(r"<legacyDrawing [^>]*/>", t).group(0)
    p.sub(S1, old, f'<drawing r:id="rIdDr"/>{old}<oleObjects><oleObject progId="Package" shapeId="1031" r:id="rIdOle"/></oleObjects>{ctl}')
    # 시트의 사용자 지정 속성 파트와 아무도 모르는 관계
    p.add("xl/customProperty1.bin", b"custom property")
    p.rel(S1, "rIdCp", R + "/customProperty", "../customProperty1.bin")
    p.sub(S1, "<drawing ", '<customProperties><customPr name="속성" r:id="rIdCp"/></customProperties><drawing ')
    p.add("xl/unknown/part1.xml", '<?xml version="1.0"?><u:part xmlns:u="urn:example:unknown">보존</u:part>', "application/vnd.example.unknown+xml")
    p.rel(WB, "rIdUnk", "urn:example:rel/unknown", "unknown/part1.xml")
    # 문서 미리 보기, 분류 레이블
    p.default("jpeg", "image/jpeg")
    p.add("docProps/thumbnail.jpeg", b"\xff\xd8\xff\xd9")
    p.rel("", "rIdThumb", "http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail", "docProps/thumbnail.jpeg")
    p.add("docMetadata/LabelInfo.xml", '<?xml version="1.0" encoding="utf-8" standalone="yes"?><clbl:labelList xmlns:clbl="http://schemas.microsoft.com/office/2020/mipLabelMetadata"><clbl:label id="{22222222-0000-4000-8000-000000000001}" enabled="1" method="Standard" siteId="{22222222-0000-4000-8000-000000000002}" removed="0"/></clbl:labelList>', "application/vnd.ms-office.classificationlabels+xml")
    p.rel("", "rIdLabel", "http://schemas.microsoft.com/office/2020/02/relationships/classificationlabels", "docMetadata/LabelInfo.xml")
    p.save(path)


def hand_macro(path, tmp):
    """매크로가 든 xlsm. vbaProject.bin은 실행되지 않는 가짜 바이트입니다."""
    p = base(tmp)
    p.sub("[Content_Types].xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml", "application/vnd.ms-excel.sheet.macroEnabled.main+xml")
    p.default("bin", "application/vnd.ms-office.vbaProject")
    p.add("xl/vbaProject.bin", b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + b"VBA" * 30)
    p.rel(WB, "rIdVba", "http://schemas.microsoft.com/office/2006/relationships/vbaProject", "vbaProject.bin")
    p.save(path)


def main():
    with tempfile.TemporaryDirectory() as d:
        tmp = pathlib.Path(d)
        for f in (xw_sheets, xw_print, xw_rules, xw_objects, xw_cells, xw_chartsheet_first, xw_1904, op_book):
            out = HERE / f"{f.__name__}.xlsx"
            f(str(out))
            freeze_zip(out)
        hand_sheet(HERE / "hand_sheet.xlsx", tmp)
        hand_parts(HERE / "hand_parts.xlsx", tmp)
        hand_macro(HERE / "hand_macro.xlsm", tmp)
        if "--libreoffice" in sys.argv and shutil.which("soffice"):
            for f in ("xw_sheets", "xw_rules", "xw_objects"):
                subprocess.run(["soffice", f"-env:UserInstallation=file://{d}/lo", "--headless", "--convert-to", "xlsx:Calc MS Excel 2007 XML", "--outdir", d, str(HERE / f"{f}.xlsx")], check=True, stdout=subprocess.DEVNULL)
                out = HERE / f"lo_{f[3:]}.xlsx"
                shutil.move(f"{d}/{f}.xlsx", out)
                freeze_zip(out)


main()
