// 색 기준 필터·정렬: the colour part of the filter button's menu and of the sort dialog.
import { useEffect, useRef, useState } from "react";
import type { ColorKey, ColumnColors, SortKey } from "../api";
import { customLists, listLabel } from "../customLists";
import { tr } from "../i18n";

export type LoadColors = () => Promise<ColumnColors | null>;

/** A column with one colour has nothing to filter or sort by. */
export const hasChoice = (list: (string | null)[]) => list.length > 1;

export const sameColor = (a: ColorKey | null | undefined, b: ColorKey) => !!a && a.font === b.font && a.color === b.color;

/** The colour the sort dialog starts with: the first real one. */
export const firstColor = (colors: ColumnColors, font: boolean): string | null =>
  (font ? colors.fonts : colors.fills).find((c) => c !== null) ?? null;

const colorName = (k: ColorKey) => k.color || tr(k.font ? "자동" : "채우기 없음");

export function Swatch(props: { value: ColorKey }) {
  const { font, color } = props.value;
  return font ? (
    <span className="color-chip" style={color ? { color } : undefined}>
      A
    </span>
  ) : (
    <span className={`color-chip ${color ? "" : "none"}`} style={color ? { background: color } : undefined} />
  );
}

export function ColorChoices(props: {
  colors: ColumnColors;
  current: ColorKey | null;
  onFilter(key: ColorKey): void;
  onSort(key: ColorKey, bottom: boolean): void;
}) {
  const { colors, current } = props;
  const groups = [
    { font: false, title: tr("셀 색"), list: colors.fills },
    { font: true, title: tr("글꼴 색"), list: colors.fonts },
  ].filter((g) => hasChoice(g.list) || current?.font === g.font);
  if (!groups.length) return <div className="muted">{tr("이 열에는 고를 색이 없습니다.")}</div>;
  return (
    <>
      {groups.map((g) => (
        <div key={g.title}>
          <div className="cp-title">{g.title}</div>
          {g.list.map((color) => {
            const key: ColorKey = { font: g.font, color };
            const on = sameColor(current, key);
            return (
              <div className="color-row" key={color ?? ""}>
                <button className={`menu-item ${on ? "on" : ""}`} aria-pressed={on} title={tr("이 색만 표시")} onClick={() => props.onFilter(key)}>
                  <Swatch value={key} />
                  {colorName(key)}
                </button>
                <button title={tr("이 색을 위로 정렬")} aria-label={tr("이 색을 위로 정렬")} onClick={() => props.onSort(key, false)}>
                  ↑
                </button>
                <button title={tr("이 색을 아래로 정렬")} aria-label={tr("이 색을 아래로 정렬")} onClick={() => props.onSort(key, true)}>
                  ↓
                </button>
              </div>
            );
          })}
        </div>
      ))}
      {colors.more && <div className="muted">{tr("색이 많아 처음 100개만 표시합니다.")}</div>}
    </>
  );
}

/** The colour list of a filter button, read when it is opened: a long column takes a moment. */
export function ColorMenu(props: { load: LoadColors; current: ColorKey | null; onFilter(key: ColorKey): void; onSort(key: ColorKey, bottom: boolean): void }) {
  const colors = useColors(props.load, "");
  return (
    <div className="filter-list color-list">
      {colors ? (
        <ColorChoices colors={colors} current={props.current} onFilter={props.onFilter} onSort={props.onSort} />
      ) : (
        <div className="muted">{tr("색을 읽는 중…")}</div>
      )}
    </div>
  );
}

/** Colours for `id`; `null` while they are read. */
function useColors(load: LoadColors, id: string): ColumnColors | null {
  const [state, setState] = useState<{ id: string; colors: ColumnColors } | null>(null);
  const latest = useRef(load);
  latest.current = load;
  useEffect(() => {
    let live = true;
    void latest.current().then((c) => live && setState({ id, colors: c ?? { fills: [], fonts: [], more: false } }));
    return () => {
      live = false;
    };
  }, [id]);
  return state?.id === id ? state.colors : null;
}

/** The 정렬 기준 and 정렬 cells of a sort dialog row. */
export function SortByCells(props: { value: SortKey; loadId: string; load: LoadColors; onChange(k: SortKey): void }) {
  const { value } = props;
  const by = !value.color ? "value" : value.color.font ? "font" : "fill";
  return (
    <>
      <td>
        <select
          value={by}
          onChange={(e) => {
            const v = e.target.value;
            props.onChange({ col: value.col, descending: false, ...(v === "value" ? {} : { color: { font: v === "font" } }) });
          }}
        >
          <option value="value">{tr("셀 값")}</option>
          <option value="fill">{tr("셀 색")}</option>
          <option value="font">{tr("글꼴 색")}</option>
        </select>
        {value.color && <SortColor key={`${by}:${props.loadId}`} id={props.loadId} load={props.load} value={value.color} onPick={(color) => props.onChange({ ...value, color })} />}
      </td>
      <td>
        <select value={value.descending ? "d" : "a"} onChange={(e) => props.onChange({ ...value, descending: e.target.value === "d" })}>
          <option value="a">{tr(value.color ? "위에 표시" : "오름차순")}</option>
          <option value="d">{tr(value.color ? "아래쪽에 표시" : "내림차순")}</option>
        </select>
        {!value.color && <SortList value={value.list} onPick={(list) => props.onChange({ ...value, list })} />}
      </td>
    </>
  );
}

/** 사용자 지정 목록 순서. */
function SortList({ value, onPick }: { value?: string[]; onPick(list?: string[]): void }) {
  const { built_in, user } = customLists();
  const lists = [...built_in, ...user];
  const at = lists.findIndex((l) => l === value);
  return (
    <select aria-label={tr("사용자 지정 목록")} value={at} onChange={(e) => onPick(lists[Number(e.target.value)])}>
      <option value={-1}>{tr("일반 순서")}</option>
      {lists.map((l, i) => (
        <option key={i} value={i}>{listLabel(l)}</option>
      ))}
    </select>
  );
}

function SortColor(props: { id: string; load: LoadColors; value: ColorKey; onPick(k: ColorKey): void }) {
  const colors = useColors(props.load, props.id);
  const { font } = props.value;
  const list = colors ? (font ? colors.fonts : colors.fills) : [];
  const pick = useRef(props.onPick);
  pick.current = props.onPick;
  const wanted = useRef(props.value.color);
  useEffect(() => {
    if (colors && wanted.current === undefined) pick.current({ font, color: firstColor(colors, font) });
  }, [colors, font]);
  if (!colors) return <span className="muted">{tr("색을 읽는 중…")}</span>;
  return (
    <div className="sort-colors">
      {list.map((color) => {
        const key: ColorKey = { font, color };
        const on = sameColor(props.value, key);
        return (
          <button key={color ?? ""} className={on ? "on" : ""} aria-pressed={on} title={colorName(key)} aria-label={colorName(key)} onClick={() => props.onPick(key)}>
            <Swatch value={key} />
          </button>
        );
      })}
      {colors.more && <span className="muted">{tr("색이 많아 처음 100개만 표시합니다.")}</span>}
    </div>
  );
}
