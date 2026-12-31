import type {
  Chart,
  NameView,
  PivotDef,
  Shape,
  Slicer,
  SparkKind,
  SparklineGroup,
} from "./api";
import type { Pos, Range } from "./grid/model";
import type { ImportChoice } from "./components/DataDialogs";

export type Dialog =
  | { kind: "prompt"; title: string; label: string; value: string; resolve(v: string | null): void }
  | { kind: "format" }
  | {
      kind: "richText";
      sheet: number;
      pos: Pos;
      runs: import("./api").TextRun[];
      selection: [number, number];
      /** The entry being typed, to go back to if the dialog is cancelled. */
      session: import("./appTypes").Session | null;
    }
  | { kind: "pasteSpecial" }
  | { kind: "recentFiles" }
  | { kind: "highlight"; cf: import("./cf").HighlightKind }
  | { kind: "cfManager" }
  | { kind: "pivot"; def: PivotDef }
  | { kind: "chart"; chart: Chart }
  | { kind: "sort"; range: Range; header: boolean }
  | { kind: "textToColumns"; range: Range; samples: string[] }
  | { kind: "duplicates"; range: Range; header: boolean }
  | { kind: "validation"; current: import("./api").Validation | null }
  | { kind: "names"; list: NameView[]; startNew: boolean }
  | { kind: "relationships" }
  | { kind: "reports" }
  | { kind: "powerQuery" }
  | { kind: "measures" }
  | { kind: "hyperlink"; text: string; current: { target: string; internal: boolean } | null }
  | { kind: "goalSeek" }
  | { kind: "analysis"; sheet: number; range: Range; header: boolean }
  | { kind: "goTo"; names: string[] }
  | { kind: "goToSpecial" }
  | { kind: "solver" }
  | { kind: "evaluate"; sheet: number; row: number; col: number }
  | { kind: "formulaGraph" }
  | { kind: "errorCheck"; sheet: number }
  | { kind: "errorOptions" }
  | { kind: "shapeFormat"; shape: Shape }
  | { kind: "sparkCreate"; spark: SparkKind; data: string; location: string }
  | { kind: "sparkStyle"; group: SparklineGroup }
  | { kind: "slicerInsert"; table: string; columns: string[]; pivot?: number; timeline?: boolean }
  | { kind: "dataTable"; range: Range }
  | { kind: "series"; range: Range; defaults: import("./api").SeriesDefaults }
  | { kind: "consolidate"; dest: Pos; sheet: string }
  | { kind: "bookProtect" }
  | { kind: "filePassword" }
  | { kind: "bookUnprotect" }
  | { kind: "customViews" }
  | { kind: "compare" }
  | { kind: "inspect" }
  | { kind: "iteration" }
  | { kind: "customLists" }
  | { kind: "scenarios"; selection: string }
  | { kind: "forecast"; sheet: number; range: Range }
  | { kind: "slicerSettings"; slicer: Slicer }
  | { kind: "print" }
  | { kind: "subtotal"; range: Range }
  | { kind: "createTable"; range: Range; header: boolean; style: string }
  | { kind: "importData"; path: string; suggested: string; csv: boolean; spreadsheet: boolean; combineInto?: string; resolve(v: ImportChoice | null): void }
  | { kind: "exportEncoding"; resolve(v: string | null | undefined): void }
  | { kind: "protect" }
  | { kind: "unprotect" }
  | null;
