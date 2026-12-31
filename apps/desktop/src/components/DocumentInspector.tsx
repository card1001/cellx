import { useEffect, useState } from "react";
import { api, errorText, type BookInfo, type InspectCategory } from "../api";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

const TITLES: Record<string, string> = {
  comments: "메모와 댓글",
  properties: "문서 속성과 개인 정보",
  hidden_sheets: "숨긴 시트",
  hidden_rows_cols: "숨긴 행과 열",
  invisible_cells: "보이지 않는 텍스트",
  far_cells: "데이터에서 멀리 떨어진 셀",
  hidden_names: "숨긴 이름",
  data_sheets: "데이터 시트와 데이터 모델",
  queries: "쿼리와 자동 보고서",
  connections: "데이터 연결",
  external_links: "외부 링크",
  pivot_caches: "피벗 테이블 캐시",
  watches_solver: "조사식, 해 찾기 모델, 시나리오",
  custom_views: "사용자 지정 보기",
  headers_footers: "머리글과 바닥글",
};

const KINDS: Record<string, string> = {
  note: "메모",
  comment: "댓글",
  person: "댓글 작성자",
  author: "만든 이",
  created: "만든 날짜",
  other: "제목·회사 등",
  hidden: "숨김",
  very_hidden: "완전 숨김",
  rows: "행",
  cols: "열",
  format: "표시 안 함 서식(;;;)",
  color: "채우기 색과 같은 글자색",
  far: "셀",
  name: "이름",
  table: "데이터 시트",
  measure: "측정값",
  dashboard: "대시보드",
  quality: "품질 규칙",
  query: "Power Query 쿼리",
  pipeline: "변환 파이프라인",
  run: "변환 실행 기록",
  report: "자동 보고서",
  database: "데이터베이스",
  web: "웹",
  file: "파일",
  workbook: "통합 문서 연결",
  link: "다른 통합 문서",
  cache: "원본 값 캐시",
  data_pivot: "데이터 시트 피벗",
  watch: "조사식",
  solver: "해 찾기",
  scenario: "시나리오",
  view: "보기",
  header: "머리글/바닥글",
  view_header: "보기의 머리글/바닥글",
};

const WARNINGS: Record<string, string> = {
  formulas_break: "이 항목을 참조하는 수식 {n}개가 오류가 됩니다.",
  names_removed: "이 시트를 참조하는 이름 {n}개도 삭제합니다.",
  charts_removed: "이 시트를 참조하는 차트 {n}개도 삭제합니다.",
  pivots_frozen: "피벗 테이블 {n}개는 값만 남고 더 이상 새로 고칠 수 없습니다.",
  filtered_rows: "필터로 숨긴 행도 삭제됩니다.",
  refs_change: "삭제하는 셀을 참조하는 수식의 결과가 달라질 수 있습니다.",
  bridges_to_values: "데이터 시트를 계산하는 수식 {n}개는 값으로 바뀝니다.",
  history_cleared: "실행 취소 기록도 모두 지워집니다.",
  sources_remain: "연결이나 쿼리가 남아 있으면 데이터를 다시 가져올 수 있습니다.",
  formulas_to_values: "외부 링크를 쓰는 수식 {n}개는 값으로 바뀝니다.",
};

const filled = (text: string, n: number) => text.replace("{n}", String(n));

/** One category: what was found, what removing does, and the confirmation. */
export function CategorySection(props: {
  category: InspectCategory;
  busy: boolean;
  asking: boolean;
  onAsk(on: boolean): void;
  onRemove(): void;
}) {
  const { category: c, busy, asking } = props;
  return (
    <section aria-label={tr(TITLES[c.id] ?? c.id)}>
      <h4 style={{ marginBottom: 4 }}>
        {tr(TITLES[c.id] ?? c.id)} ({c.count}){" "}
        <button disabled={busy} onClick={() => props.onAsk(true)}>
          {tr("모두 제거")}
        </button>
      </h4>
      <div className="hint">
        .cellx: {c.count} · .xlsx: {c.xlsx_count}
        {c.id === "data_sheets" && ` (${tr("xlsx에는 「데이터 시트도 탭으로 넣기」를 고를 때만 행이 들어갑니다.")})`}
      </div>
      {!c.undoable && <div className="hint">{tr("제거하면 실행 취소할 수 없습니다.")}</div>}
      {c.warnings.map((w) => (
        <div key={w.code} className="hint">
          ⚠ {filled(tr(WARNINGS[w.code] ?? w.code), w.count)}
        </div>
      ))}
      {asking && (
        <div className="actions" role="group">
          <span>{c.undoable ? tr("제거할까요? 실행 취소할 수 있습니다.") : tr("제거할까요? 실행 취소할 수 없습니다.")}</span>
          <button className="primary" disabled={busy} onClick={props.onRemove}>
            {tr("제거")}
          </button>
          <button onClick={() => props.onAsk(false)}>{tr("취소")}</button>
        </div>
      )}
      <details>
        <summary>{tr("위치와 내용")}</summary>
        <ul>
          {c.items.map((item, i) => (
            <li key={i}>
              {tr(KINDS[item.kind] ?? item.kind)}
              {item.place && ` · ${item.place}`}
              {item.detail && `: ${item.detail}`}
              {!item.xlsx && <span className="hint"> [.cellx]</span>}
            </li>
          ))}
          {c.count > c.items.length && <li>{filled(tr("그 밖에 {n}개"), c.count - c.items.length)}</li>}
        </ul>
      </details>
    </section>
  );
}

export function DocumentInspector(props: {
  /** 다른 이름으로 저장; true when the open document is now the copy. */
  onSaveCopy(): Promise<boolean>;
  onRemoved(info: BookInfo, category: string): void;
  onClose(): void;
}) {
  const [found, setFound] = useState<InspectCategory[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [copied, setCopied] = useState(false);
  // The category whose removal waits for a confirmation.
  const [asking, setAsking] = useState<string | null>(null);

  const load = () => api.inspectDocument().then(setFound, (e) => setError(errorText(e)));
  useEffect(() => {
    void load();
  }, []);

  const work = async (action: () => Promise<void>) => {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (e) {
      setError(errorText(e));
    }
    setBusy(false);
  };

  const remove = (category: InspectCategory) =>
    work(async () => {
      setAsking(null);
      props.onRemoved(await api.removeInspected(category.id), category.id);
      await load();
    });

  const shown = found?.filter((c) => c.count > 0) ?? [];
  const clean = found?.filter((c) => c.count === 0) ?? [];

  return (
    <Modal title={tr("문서 검사")} wide onClose={props.onClose}>
      <div className="modal-body" style={{ maxHeight: "65vh", overflow: "auto" }}>
        <p className="hint">
          {tr("파일에 담겨 받는 사람에게 전달되는 내용입니다. 제거한 뒤 저장해야 파일에 반영됩니다.")}{" "}
          {tr("회사, 사용자 지정 속성, 제목 속성은 CellX가 저장하는 파일에 들어가지 않습니다. 열었던 원본 파일에는 남아 있을 수 있습니다.")}
        </p>
        <button disabled={busy} onClick={() => void work(async () => setCopied(await props.onSaveCopy()))}>
          {tr("사본으로 검사")}
        </button>{" "}
        <span className="hint">
          {copied ? tr("이제 사본이 열려 있습니다. 원본은 바뀌지 않습니다.") : tr("다른 이름으로 저장한 뒤 그 사본에서 제거합니다.")}
        </span>
        {error && <p role="alert">{error}</p>}
        {!found && !error && <p>{tr("검사하는 중…")}</p>}
        {found && shown.length === 0 && <p>{tr("제거할 내용이 없습니다.")}</p>}
        {shown.map((c) => (
          <CategorySection
            key={c.id}
            category={c}
            busy={busy}
            asking={asking === c.id}
            onAsk={(on) => setAsking(on ? c.id : null)}
            onRemove={() => void remove(c)}
          />
        ))}
        {found && clean.length > 0 && (
          <p className="hint">
            {tr("없는 항목")}: {clean.map((c) => tr(TITLES[c.id] ?? c.id)).join(" · ")}
          </p>
        )}
      </div>
    </Modal>
  );
}
