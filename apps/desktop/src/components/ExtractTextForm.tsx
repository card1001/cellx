import { tr } from "../i18n";
import { choiceTakesCount, EXTRACT_CHOICES, extractChoiceLabel, type ExtractChoice, type ExtractDraft } from "../textExtract";

/** The "extract text" part of the data cleaning form (Excel LEFT, RIGHT, TEXTBEFORE, TEXTAFTER). */
export function ExtractTextForm({ draft, columns, onChange }: {
  draft: ExtractDraft;
  columns: string[];
  onChange: (draft: ExtractDraft) => void;
}) {
  return <>
    <label>{tr("텍스트 추출 열")}
      <select value={draft.column} onChange={(e) => onChange({ ...draft, column: e.target.value })}>
        <option value="">{tr("추출 안 함")}</option>
        {columns.map((name) => <option key={name} value={name}>{name}</option>)}
      </select>
    </label>
    {draft.column && <>
      <label>{tr("추출할 부분")}
        <select value={draft.choice} onChange={(e) => {
          const choice = e.target.value as ExtractChoice;
          // Switching between a count and a delimiter clears a value that no longer fits.
          const amount = choiceTakesCount(choice) === choiceTakesCount(draft.choice) ? draft.amount : choiceTakesCount(choice) ? "3" : "@";
          onChange({ ...draft, choice, amount });
        }}>
          {EXTRACT_CHOICES.map((choice) => <option key={choice} value={choice}>{extractChoiceLabel(choice)}</option>)}
        </select>
      </label>
      <label>{choiceTakesCount(draft.choice) ? tr("글자 수") : tr("구분자")}
        <input type={choiceTakesCount(draft.choice) ? "number" : "text"} min={1} value={draft.amount}
          onChange={(e) => onChange({ ...draft, amount: e.target.value })} />
      </label>
      <label>{tr("새 열 이름")}
        <input value={draft.asName} placeholder={tr("비우면 원래 열을 바꿈")}
          onChange={(e) => onChange({ ...draft, asName: e.target.value })} />
      </label>
    </>}
  </>;
}
