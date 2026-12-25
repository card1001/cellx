// 보기 → 페이지 나누기 미리 보기: the switch, its own zoom and its menu items.
// The pages are drawn by `grid/pageBreakView.ts`.
import { useEffect, useRef, useState } from "react";
import { api, type CellView } from "../api";
import type { SheetSource } from "../grid/sources";
import { tr } from "../i18n";
import type { MenuItem } from "./Menu";

/** Excel opens the preview at 60%. */
const PREVIEW_ZOOM = 60;

type SheetView = { sheet: number; preview: boolean; zoom: number | null };

/** The sheet's view, and the zoom that goes with it: the preview keeps its own. */
export function usePageView(sheet: number | null, baseZoom: number, setBaseZoom: (z: number | ((z: number) => number)) => void, changed: () => void) {
  const [view, setView] = useState<SheetView | null>(null);
  const current = view && view.sheet === sheet ? view : null;
  const previewing = !!current?.preview;
  const zoom = previewing ? (current!.zoom ?? PREVIEW_ZOOM) / 100 : baseZoom;
  const now = useRef({ sheet, current, previewing, zoom, changed });
  now.current = { sheet, current, previewing, zoom, changed };
  const [actions] = useState(() => {
    const save = (next: SheetView) => {
      now.current = { ...now.current, current: next, previewing: next.preview };
      setView(next);
      return api.setPageView(next.sheet, { preview: next.preview, zoom: next.zoom });
    };
    return {
      setZoom(z: number | ((z: number) => number)) {
        const { current, previewing, zoom } = now.current;
        if (!previewing || !current) return setBaseZoom(z);
        const next = typeof z === "function" ? z(zoom) : z;
        now.current.zoom = next;
        void save({ ...current, zoom: Math.round(next * 100) }).catch(() => {});
      },
      showPreview(preview: boolean) {
        const { sheet, current } = now.current;
        if (sheet === null || !!current?.preview === preview) return;
        void save({ sheet, preview, zoom: current?.zoom ?? null }).then(() => now.current.changed(), () => {});
      },
      /** The view as the file keeps it, read with the sheet's other settings. */
      loadPageView(sheet: number, v: { preview: boolean; zoom: number | null } | null) {
        setView(v ? { sheet, preview: !!v.preview, zoom: v.zoom ?? null } : null);
      },
    };
  });
  return { previewing, zoom, pageView: current, ...actions };
}

/** The sheet's cells, for how far their text runs; empty when `of` is null. */
export function usePrintText(of: { sheet: number; source: unknown; version: unknown } | null): Map<string, CellView> {
  const [cells, setCells] = useState(() => new Map<string, CellView>());
  useEffect(() => {
    if (!of) return setCells(new Map());
    const src = of.source as SheetSource;
    let live = true;
    void api
      .viewport(of.sheet, 1, 1, Math.min(Math.max(1, src.lastRow), 20001), Math.max(1, src.lastCol))
      .then((v) => live && setCells(new Map(v.cells.map((c) => [`${c.row}:${c.col}`, c]))))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [of?.sheet, of?.source, of?.version]);
  return cells;
}

export function pageMenu(actions: { pageBreak(kind: "insert" | "remove" | "reset"): void; printArea(set: boolean): void }, hasArea: boolean): MenuItem[] {
  return [
    { separator: true },
    { label: "페이지 나누기 삽입", onClick: () => actions.pageBreak("insert") },
    { label: "페이지 나누기 제거", onClick: () => actions.pageBreak("remove") },
    { label: "페이지 나누기 모두 원래대로", onClick: () => actions.pageBreak("reset") },
    { label: "인쇄 영역 설정", onClick: () => actions.printArea(true) },
    { label: "인쇄 영역 해제", disabled: !hasArea, onClick: () => actions.printArea(false) },
  ];
}

export function PageViewButtons(props: { preview: boolean; onChange(preview: boolean): void }) {
  return (
    <span className="page-views">
      <button className={props.preview ? "" : "on"} aria-pressed={!props.preview} title={tr("기본")} onClick={() => props.onChange(false)}>
        ▦
      </button>
      <button className={props.preview ? "on" : ""} aria-pressed={props.preview} title={tr("페이지 나누기 미리 보기")} onClick={() => props.onChange(true)}>
        ⿴
      </button>
    </span>
  );
}
