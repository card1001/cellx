// 사용자 지정 목록 순서 정렬: 필터 단추 메뉴와 데이터 시트에서 고르는 부분.
import { useEffect, useState } from "react";
import { customLists, fileLists, listLabel, mergeLists, sameList } from "../customLists";
import type { DataSource } from "../grid/sources";
import { tr } from "../i18n";

/** Built-in lists, those the open file brought, then the app's own. */
export function useLists(): string[][] {
  const [file, setFile] = useState<string[][]>([]);
  useEffect(() => {
    let live = true;
    void fileLists().then((l) => live && setFile(l));
    return () => {
      live = false;
    };
  }, []);
  const { built_in, user } = customLists();
  return mergeLists(built_in, file, user);
}

export function ListSortMenu(props: { current?: string[]; onSort(descending: boolean, list: string[]): void }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button className="menu-item" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="menu-icon">{open ? "▾" : "▸"}</span>
        {tr("사용자 지정 목록으로 정렬")}
      </button>
      {open && <ListChoices {...props} />}
    </>
  );
}

function ListChoices(props: { current?: string[]; onSort(descending: boolean, list: string[]): void }) {
  const lists = useLists();
  return (
    <div className="filter-list color-list">
      {lists.map((list, i) => (
        <div className="color-row" key={i}>
          <button className={`menu-item ${sameList(list, props.current) ? "on" : ""}`} title={tr("목록 순서대로 정렬")} onClick={() => props.onSort(false, list)}>
            {listLabel(list)}
          </button>
          <button title={tr("목록 역순으로 정렬")} aria-label={tr("목록 역순으로 정렬")} onClick={() => props.onSort(true, list)}>
            ↓
          </button>
        </div>
      ))}
    </div>
  );
}

/** A data sheet's sort of `column` by a list. The header click keeps the list and turns it around. */
export function DataListSort(props: { source: DataSource; column: string; onChange(): void }) {
  const { source, column } = props;
  const lists = useLists();
  const text = source.info.columns.find((c) => c.name === column)?.kind === "Text";
  const current = source.sort?.column === column ? source.sort.list : undefined;
  const at = lists.findIndex((l) => sameList(l, current));
  return (
    <select
      aria-label={tr("사용자 지정 목록으로 정렬")}
      disabled={!text}
      value={at}
      onChange={(e) => {
        const list = lists[Number(e.target.value)];
        source.setView(list ? { column, descending: false, list } : null, source.filters);
        props.onChange();
      }}
    >
      <option value={-1}>{tr("사용자 지정 목록으로 정렬")}</option>
      {lists.map((l, i) => (
        <option key={i} value={i}>{listLabel(l)}</option>
      ))}
    </select>
  );
}
