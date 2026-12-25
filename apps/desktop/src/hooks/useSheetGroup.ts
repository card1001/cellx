import { useEffect, useRef, useState } from "react";
import type { BookInfo } from "../api";
import { onSheetGroup, setSheetGroup } from "../sheetGroup";

/**
 * The sheets selected together, kept by name so that reordering keeps them.
 * `active` is the sheet on screen (null for a data sheet or dashboard). The
 * group ends when the sheet on screen is not in it, or one of its sheets is
 * gone or hidden; while a formula is being pointed (`editing`) it stays.
 */
export function useSheetGroup(
  info: BookInfo | null,
  active: number | null,
  editing: boolean,
  on: { refused(message: string): void; edited(sheets: number[]): void },
) {
  const [names, setNames] = useState<string[]>([]);
  const namesRef = useRef(names);
  const infoRef = useRef(info);
  infoRef.current = info;
  const find = (list: string[]) =>
    list.map((n) => infoRef.current?.sheets.indexOf(n) ?? -1).filter((i) => i >= 0 && !infoRef.current?.tabs?.[i]?.hidden);
  const apply = (next: string[]) => {
    namesRef.current = next;
    setSheetGroup(find(next));
    setNames(next);
  };
  const indices = find(namesRef.current);
  setSheetGroup(indices);

  useEffect(() => {
    if (!names.length || editing) return;
    if (indices.length !== names.length || active === null || !indices.includes(active)) apply([]);
  });

  const onRef = useRef(on);
  onRef.current = on;
  useEffect(() => {
    onSheetGroup({ refused: (m) => onRef.current.refused(m), edited: (s) => onRef.current.edited(s) });
    return () => {
      onSheetGroup(null);
      setSheetGroup([]);
    };
  }, []);

  return { names: namesRef, indices: indices.length > 1 ? indices : [], apply };
}
