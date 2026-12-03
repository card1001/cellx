"""Restore Excel's own values in LibreOffice-converted xlsx files.

LibreOffice recalculates some formulas when converting .xls (add-ins, external
links) and writes constants with 15 significant digits. This rewrites the cached
value of every formula cell and every numeric constant from the original .xls
(read with xlrd), so `cellx compat` compares against what Excel saved.

usage: xls_restore_values.py <xls dir> <converted xlsx dir> <out dir>
       (files are matched by name: a.xls <-> a.xlsx)
"""
import xlrd, zipfile, re, glob, os, sys, html
from xml.sax.saxutils import escape
ERR={0:'#NULL!',7:'#DIV/0!',15:'#VALUE!',23:'#REF!',29:'#NAME?',36:'#NUM!',42:'#N/A'}
def col(s):
    n=0
    for ch in s: n=n*26+ord(ch)-64
    return n-1
cellre=re.compile(r'<c r="([A-Z]+)(\d+)"([^>]*?)>(<f[^>]*?(?:/>|>.*?</f>))(?:<v>(.*?)</v>|<v/>)?</c>',re.S)
IN,OUT,DST=sys.argv[1:4]
changed=total=consts=0
numre=re.compile(r'<c r="([A-Z]+)(\d+)"([^>]*)><v>([^<]*)</v></c>'); os.makedirs(DST,exist_ok=True)
for x in sorted(glob.glob(os.path.join(OUT,'*.xlsx'))):
    b=os.path.basename(x)[:-5]
    try: bk=xlrd.open_workbook(os.path.join(IN,b+'.xls'),logfile=open(os.devnull,'w'))
    except Exception: continue
    zin=zipfile.ZipFile(x); wbxml=zin.read('xl/workbook.xml').decode()
    rels=zin.read('xl/_rels/workbook.xml.rels').decode()
    rid={m.group(1):m.group(2) for m in re.finditer(r'Id="(rId\d+)"[^>]*?Target="([^"]+)"',rels)}
    rid.update({m.group(2):m.group(1) for m in re.finditer(r'Target="([^"]+)"[^>]*?Id="(rId\d+)"',rels)})
    sheets=[rid.get(m.group(1)) for m in re.finditer(r'<sheet [^>]*?r:id="(rId\d+)"',wbxml)]
    names=[html.unescape(m.group(1)) for m in re.finditer(r'<sheet name="([^"]*)"',wbxml)]
    xls={s.name:s for s in bk.sheets()}
    out=zipfile.ZipFile(os.path.join(DST,b+'.xlsx'),'w',zipfile.ZIP_DEFLATED)
    for item in zin.infolist():
        data=zin.read(item.filename)
        for name,t in zip(names,sheets):
            if t and item.filename=='xl/'+t.lstrip('/').removeprefix('xl/') and name in xls:
                sh=xls[name]
                def rep(m):
                    global changed,total
                    r=int(m.group(2))-1; c=col(m.group(1))
                    if r>=sh.nrows or c>=sh.ncols: return m.group(0)
                    ty=sh.cell_type(r,c); v=sh.cell_value(r,c)
                    attrs=re.sub(r'\s+t="[^"]*"','',m.group(3))
                    if ty==xlrd.XL_CELL_NUMBER or ty==xlrd.XL_CELL_DATE: t,val='',repr(float(v)).removesuffix('.0') if float(v).is_integer() and abs(v)<1e15 else repr(float(v))
                    elif ty==xlrd.XL_CELL_TEXT: t,val=' t="str"',escape(v)
                    elif ty==xlrd.XL_CELL_BOOLEAN: t,val=' t="b"',str(int(v))
                    elif ty==xlrd.XL_CELL_ERROR: t,val=' t="e"',ERR.get(v,'#N/A')
                    else: t,val=' t="str"',''
                    new=f'<c r="{m.group(1)}{m.group(2)}"{attrs}{t}>{m.group(4)}<v>{val}</v></c>'
                    total+=1
                    if (m.group(5) or '')!=val: changed+=1
                    return new
                data=cellre.sub(rep,data.decode())
                def repn(m):
                    global consts
                    r=int(m.group(2))-1; c=col(m.group(1))
                    if ('t=' in m.group(3) and 't="n"' not in m.group(3)) or r>=sh.nrows or c>=sh.ncols or sh.cell_type(r,c) not in (xlrd.XL_CELL_NUMBER,xlrd.XL_CELL_DATE): return m.group(0)
                    v=float(sh.cell_value(r,c)); val=repr(v)
                    if val!=m.group(4): consts+=1
                    return f'<c r="{m.group(1)}{m.group(2)}"{m.group(3)}><v>{val}</v></c>'
                data=numre.sub(repn,data).encode()
        out.writestr(item,data)
    out.close()
print('formula cells',total,'value text changed',changed,'consts',consts)
