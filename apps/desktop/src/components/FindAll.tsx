// 모두 찾기: the list of matches under the find dialog.
import type { FindAllPage, FindMatch } from "../api";
import { formatCount } from "../appUtils";
import { tr } from "../i18n";
import { colName } from "../grid/model";

/** Matches read at a time. */
export const FIND_PAGE = 500;

/** The next page after the ones on screen. The count is the newest one. */
export const addPage = (a: FindAllPage, b: FindAllPage): FindAllPage => ({ total: b.total, items: [...a.items, ...b.items] });

export function FindAllList(props: { found: FindAllPage; sheets: string[]; busy: boolean; onGoTo(m: FindMatch): void; onMore(): void }) {
  const { found } = props;
  return (
    <div className="find-all">
      <div className="muted" role="status">
        {found.total === 0
          ? tr("찾는 내용이 없습니다.")
          : `${tr("찾은 셀")}: ${formatCount(found.total)}${found.items.length < found.total ? ` (${tr("표시")}: ${formatCount(found.items.length)})` : ""}`}
      </div>
      {found.items.length > 0 && (
        <div className="find-all-list">
          <table className="cf-table">
            <thead>
              <tr>
                <th>{tr("시트")}</th>
                <th>{tr("셀")}</th>
                <th>{tr("값")}</th>
                <th>{tr("수식")}</th>
              </tr>
            </thead>
            <tbody>
              {found.items.map((m) => (
                <tr key={`${m.sheet}:${m.row}:${m.col}`} onClick={() => props.onGoTo(m)}>
                  <td>{props.sheets[m.sheet] ?? ""}</td>
                  <td>
                    <button type="button" className="link">
                      {`${colName(m.col)}${m.row}`}
                    </button>
                  </td>
                  <td title={m.value}>{m.value}</td>
                  <td title={m.formula ?? ""}>{m.formula ?? ""}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {found.items.length > 0 && found.items.length < found.total && (
        <button type="button" disabled={props.busy} onClick={props.onMore}>
          {tr("더 보기")}
        </button>
      )}
    </div>
  );
}
