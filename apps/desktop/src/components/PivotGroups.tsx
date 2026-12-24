// 피벗 접기·펼치기의 +/− 단추, 오른쪽 클릭 메뉴와 원본 행 보기의 안내.
import type { PivotCell, PivotCollapseChange, PivotDrill, PivotToggle } from "../api";
import { tr } from "../i18n";
import type { MenuItem } from "./Menu";

interface Geo {
  cellRect(r: number, c: number): { x: number; y: number; w: number; h: number };
  zoom: number;
  width: number;
  height: number;
}

export function PivotToggleLayer({ toggles, geo, onToggle }: { toggles: PivotToggle[]; geo: Geo; onToggle(t: PivotToggle): void }) {
  return (
    <>
      {toggles.map((t) => {
        const rc = geo.cellRect(t.row, t.col);
        const size = Math.min(13 * geo.zoom, rc.h - 2);
        const x = rc.x + rc.w - size - 2;
        const y = rc.y + (rc.h - size) / 2;
        if (size < 6 || x < 0 || y < 0 || x > geo.width || y > geo.height) return null;
        const title = `${t.item}: ${tr(t.collapsed ? "확장" : "축소")}`;
        return (
          <button
            key={`${t.pivot}-${t.row}-${t.col}`}
            className="pivot-toggle"
            style={{ left: x, top: y, width: size, height: size, fontSize: size - 2 }}
            title={title}
            aria-label={title}
            aria-expanded={!t.collapsed}
            onMouseDown={(e) => e.stopPropagation()}
            onDoubleClick={(e) => e.stopPropagation()}
            onClick={() => onToggle(t)}
          >
            {t.collapsed ? "+" : "−"}
          </button>
        );
      })}
    </>
  );
}

/** What a toggle (button or double-click) of a label changes. */
export function toggled(field: string, item: string, collapsed: boolean): PivotCollapseChange {
  return { kind: "Item", field, item, collapsed: !collapsed };
}

/** The context menu's entries for a pivot cell. */
export function pivotCellMenu(cell: PivotCell | null, change: (c: PivotCollapseChange) => void, drill: () => void): MenuItem[] {
  if (!cell) return [];
  const items: MenuItem[] = [];
  if (cell.kind === "value") items.push({ label: "원본 행 보기", onClick: drill });
  if (cell.kind === "label" && cell.field !== null && cell.item !== null) {
    const { field, item, collapsed } = cell;
    if (cell.expandable) {
      items.push({ label: collapsed ? "확장" : "축소", onClick: () => change(toggled(field, item, collapsed)) });
      items.push({ label: "전체 필드 확장", onClick: () => change({ kind: "Field", field, collapsed: false }) });
      items.push({ label: "전체 필드 축소", onClick: () => change({ kind: "Field", field, collapsed: true }) });
    }
  }
  if (cell.groups) {
    items.push({ label: "모두 확장", onClick: () => change({ kind: "All", collapsed: false }) });
    items.push({ label: "모두 축소", onClick: () => change({ kind: "All", collapsed: true }) });
  }
  return items;
}

/** The question or notice for rows that do not fit on a sheet. */
export function tooLargeMessage(out: Extract<PivotDrill, { kind: "TooLarge" }>): string {
  const count = `${tr("원본 행 수")}: ${out.rows.toLocaleString()} (${tr("시트에 넣을 수 있는 최대")}: ${out.limit.toLocaleString()})`;
  return `${count}\n${tr(out.data_sheet ? "새 데이터 시트로 만들까요?" : "필터를 걸거나 더 안쪽의 셀을 선택하세요.")}`;
}
