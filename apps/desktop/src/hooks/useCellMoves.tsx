import { useState } from "react";
import { api, type Range, type RecalcStats, type ShiftHow, type TableEdit, type TableView } from "../api";
import { selectionKind, startChoice, tableAround, type MoveMode } from "../cellMoves";
import { MoveCellsDialog } from "../components/MoveCellsDialog";

/** 셀 삽입·삭제, 복사한 셀 삽입 and rows and columns of a table, for the selection. */
export function useCellMoves(app: {
  /** Whether an ordinary sheet is on screen. */
  onSheet(): boolean;
  ranges(): Range[];
  size(): { rows: number; cols: number };
  tables: TableView[];
  /** What waits to be pasted. */
  copied: "copy" | "cut" | null;
  /** Runs a command on the sheet on screen (nothing on other tabs). */
  run(label: string, fn: (sheet: number) => Promise<RecalcStats>): Promise<RecalcStats | null | undefined>;
  done(st: RecalcStats): Promise<void>;
  refuse(message: string): void;
  /** Says that several ranges are too many, if there are. */
  refuseMulti(): boolean;
  focus(): void;
}) {
  const [mode, setMode] = useState<MoveMode | null>(null);

  const finish = async (work: Promise<RecalcStats | null | undefined>) => {
    const st = await work;
    if (st) await app.done(st);
  };
  const move = (insert: boolean, how: ShiftHow) =>
    void finish(app.run(insert ? "셀 삽입" : "셀 삭제", (s) => api.moveCells(s, app.ranges(), insert, how)));
  const paste = (right: boolean) => {
    const at = app.ranges()[0];
    void finish(app.run(app.copied === "cut" ? "잘라낸 셀 삽입" : "복사한 셀 삽입", (s) => api.insertCopied(s, at.r0, at.c0, right)));
  };
  // Whole rows and columns leave nothing to ask.
  const ask = (next: "insert" | "delete") => {
    if (!app.onSheet()) return;
    const kind = selectionKind(app.ranges(), app.size());
    if (kind === "cells") setMode(next);
    else move(next === "insert", kind);
  };
  const insertCopied = () => {
    if (!app.copied) return app.refuse("먼저 셀을 복사하거나 잘라내세요.");
    if (!app.onSheet() || app.refuseMulti()) return;
    const kind = selectionKind(app.ranges(), app.size());
    if (kind === "cells") setMode(app.copied);
    else paste(kind === "columns");
  };

  return {
    insertCells: () => ask("insert"),
    removeCells: () => ask("delete"),
    insertCopied,
    /** Ctrl+Shift+'+': after a copy, what was copied goes in, as in Excel. */
    insert: () => (app.copied ? insertCopied() : ask("insert")),
    remove: () => ask("delete"),
    inTable: () => app.ranges().length === 1 && tableAround(app.tables, app.ranges()[0]) !== null,
    tableLines: (rows: boolean, change: TableEdit) => {
      if (app.refuseMulti()) return;
      void finish(app.run(change === "delete" ? "표 행·열 삭제" : "표 행·열 삽입", (s) => api.editTableLines(s, app.ranges()[0], rows, change)));
    },
    dialog: mode && (
      <MoveCellsDialog
        mode={mode}
        start={startChoice(app.ranges()[0])}
        onClose={() => {
          setMode(null);
          app.focus();
        }}
        onOk={(how) => {
          setMode(null);
          app.focus();
          if (mode === "insert" || mode === "delete") move(mode === "insert", how);
          else paste(how === "horizontal");
        }}
      />
    ),
  };
}
