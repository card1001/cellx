// 데이터 → 예측 시트: options of a new sheet with FORECAST.ETS formulas.
import { useEffect, useState } from "react";
import { errorText, api, type ForecastInfo, type ForecastOptions } from "../api";
import { colName, type Range } from "../grid/model";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

/** The timeline and value ranges of a selected block: its first two columns, or rows when it lies on its side. */
export function forecastRanges(rg: Range): { timeline: string; values: string } {
  const text = (r0: number, c0: number, r1: number, c1: number) => `$${colName(c0)}$${r0}:$${colName(c1)}$${r1}`;
  const [rows, cols] = [rg.r1 - rg.r0 + 1, rg.c1 - rg.c0 + 1];
  if (cols > rows && rows >= 2) return { timeline: text(rg.r0, rg.c0, rg.r0, rg.c1), values: text(rg.r0 + 1, rg.c0, rg.r0 + 1, rg.c1) };
  return { timeline: text(rg.r0, rg.c0, rg.r1, rg.c0), values: cols >= 2 ? text(rg.r0, rg.c0 + 1, rg.r1, rg.c0 + 1) : "" };
}

/** Confidence in percent and season as typed → options, or what is wrong (Korean source text). */
export function forecastOptions(f: { timeline: string; values: string; end: string; confidence: string; auto: boolean; season: string }): ForecastOptions | { error: string } {
  const confidence = Number(f.confidence);
  if (!f.confidence.trim() || !(confidence > 0 && confidence < 100)) return { error: "신뢰 구간은 0%보다 크고 100%보다 작아야 합니다" };
  const season = Number(f.season);
  if (!f.auto && (!f.season.trim() || !Number.isInteger(season) || season < 0 || season > 8760)) return { error: "계절 길이는 0부터 8760까지의 정수여야 합니다" };
  // 95 / 100 is 0.95, but 99.7 / 100 is 0.997 only after rounding.
  return { timeline: f.timeline.trim(), values: f.values.trim(), end: f.end.trim(), confidence: Number((confidence / 100).toPrecision(12)), seasonality: f.auto ? null : season };
}

export function ForecastDialog(props: { sheet: number; range: Range; onCreate(o: ForecastOptions): Promise<string | null>; onClose(): void }) {
  const [ranges, setRanges] = useState(() => forecastRanges(props.range));
  const [info, setInfo] = useState<ForecastInfo | null>(null);
  const [end, setEnd] = useState<string | null>(null);
  const [confidence, setConfidence] = useState("95");
  const [auto, setAuto] = useState(true);
  const [season, setSeason] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  // The history is checked a moment after typing stops.
  useEffect(() => {
    let live = true;
    setInfo(null);
    if (!ranges.timeline.trim() || !ranges.values.trim()) return;
    const timer = setTimeout(() => {
      api
        .forecastInfo(props.sheet, ranges.timeline, ranges.values)
        .then((i) => {
          if (!live) return;
          setInfo(i);
          setError("");
        })
        .catch((e) => live && setError(errorText(e)));
    }, 250);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [props.sheet, ranges]);

  const create = async () => {
    const o = forecastOptions({ ...ranges, end: end ?? info?.end ?? "", confidence, auto, season });
    if ("error" in o) return setError(o.error);
    setBusy(true);
    const problem = await props.onCreate(o);
    // Closed when it worked.
    if (problem !== null) {
      setError(problem);
      setBusy(false);
    }
  };

  return (
    <Modal title={tr("예측 시트")} onClose={props.onClose}>
      <form
        className="modal-body shape-fmt forecast-form"
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <label className="shape-fmt-row">
          <span>{tr("시간 표시줄 범위")}</span>
          <input autoFocus value={ranges.timeline} onChange={(e) => setRanges({ ...ranges, timeline: e.target.value })} />
        </label>
        <label className="shape-fmt-row">
          <span>{tr("값 범위")}</span>
          <input value={ranges.values} onChange={(e) => setRanges({ ...ranges, values: e.target.value })} />
        </label>
        <label className="shape-fmt-row">
          <span>{tr("예측 종료")}</span>
          <input value={end ?? info?.end ?? ""} onChange={(e) => setEnd(e.target.value)} />
        </label>
        <label className="shape-fmt-row">
          <span>{tr("신뢰 구간(%)")}</span>
          <input value={confidence} inputMode="decimal" onChange={(e) => setConfidence(e.target.value)} />
        </label>
        <div className="shape-fmt-row">
          <span>{tr("계절성")}</span>
          <label className="check">
            <input type="radio" name="season" checked={auto} onChange={() => setAuto(true)} /> {tr("자동으로 검색")}
          </label>
          <label className="check">
            <input type="radio" name="season" checked={!auto} onChange={() => setAuto(false)} /> {tr("수동으로 설정")}
          </label>
          <input className="forecast-season" aria-label={tr("계절 길이")} disabled={auto} value={season} inputMode="numeric" onChange={(e) => setSeason(e.target.value)} />
        </div>
        {info && (
          <p className="muted">
            {tr("기록 시점")}: {info.points.toLocaleString()}
            {info.filled > 0 && ` (${tr("빠져서 채운 시점")}: ${info.filled.toLocaleString()})`} · {tr("마지막 시점")}: {info.last} · {tr("찾은 계절 길이")}: {info.season > 1 ? info.season : tr("없음")}
          </p>
        )}
        <div className="hint">{tr("수동 계절 길이 0은 계절 없음입니다. CellX의 지수 평활은 Excel과 초기값·최적화 방식이 달라, 같은 수식이라도 Excel에서 다시 계산하면 값이 다를 수 있습니다.")}</div>
        {error && <p className="error">{tr(error)}</p>}
        <div className="actions">
          <button type="submit" className="primary" disabled={busy || !info}>{tr("만들기")}</button>
          <button type="button" onClick={props.onClose}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}
