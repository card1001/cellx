// 홈 → 셀 스타일: the gallery of built-in and user cell styles.
import { useEffect, useState } from "react";
import type { CellStyleGallery, CellStyleInfo } from "../api";
import { getActiveLocale, tr } from "../i18n";
import { Dropdown } from "./Menu";

export interface CellStyleActions {
  load(): Promise<CellStyleGallery | undefined>;
  apply(name: string): void;
  create(): void;
  update(name: string): void;
  rename(name: string): void;
  remove(name: string): void;
}

const SECTIONS = ["사용자 지정", "좋음, 나쁨 및 보통", "데이터 및 모델", "제목", "테마 셀 스타일", "표시 형식"];

// These names also mean other things elsewhere, so they are translated apart.
const AMBIGUOUS: Record<string, string> = { 보통: "보통 (셀 스타일)", 계산: "계산 (셀 스타일)", 입력: "입력 (셀 스타일)" };
const styleName = (label: string) => (getActiveLocale() === "ko-KR" ? label : tr(AMBIGUOUS[label] ?? label));

function css(s: CellStyleInfo): React.CSSProperties {
  const p = s.preview;
  const line = (c: string | null) => (c ? `2px solid ${c}` : undefined);
  return {
    background: p.fill ?? "#fff",
    color: p.color ?? "#000",
    fontWeight: p.bold ? 700 : 400,
    fontStyle: p.italic ? "italic" : "normal",
    textDecoration: p.underline ? "underline" : "none",
    fontSize: Math.min(p.size + 1, 17),
    borderTop: line(p.border_top),
    borderBottom: line(p.border_bottom),
    borderLeft: line(p.border_left),
  };
}

export function CellStylePanel(props: { actions: CellStyleActions; close(): void }) {
  const [gallery, setGallery] = useState<CellStyleGallery>();
  const a = props.actions;
  // Read when the panel opens, so it shows the active cell and new styles.
  useEffect(() => {
    let live = true;
    void a.load().then((g) => live && setGallery(g));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return <CellStyleList gallery={gallery} actions={a} close={props.close} />;
}

export function CellStyleList(props: { gallery?: CellStyleGallery; actions: CellStyleActions; close(): void }) {
  const { gallery, actions: a } = props;
  const act = (run: () => void) => () => {
    props.close();
    run();
  };
  return (
    <div className="cell-styles" onMouseDown={(e) => e.preventDefault()}>
      {SECTIONS.map((section) => {
        const styles = gallery?.styles.filter((s) => s.section === section) ?? [];
        if (!styles.length) return null;
        return (
          <section key={section}>
            <h4>{tr(section)}</h4>
            <div className="cell-style-grid">
              {styles.map((s) => {
                const label = s.label ? styleName(s.label) : s.name;
                const on = gallery?.active === s.name;
                return (
                  <div key={s.name} className="cell-style-item">
                    <button className={`cell-style${on ? " on" : ""}`} aria-pressed={on} title={label} style={css(s)} onClick={act(() => a.apply(s.name))}>
                      {label}
                    </button>
                    {s.custom && (
                      <span className="cell-style-tools">
                        <button title={tr("선택한 셀의 서식으로 바꾸기")} onClick={act(() => a.update(s.name))}>↻</button>
                        <button title={tr("이름 바꾸기")} onClick={act(() => a.rename(s.name))}>✎</button>
                        <button title={tr("스타일 삭제")} onClick={act(() => a.remove(s.name))}>✕</button>
                      </span>
                    )}
                  </div>
                );
              })}
            </div>
          </section>
        );
      })}
      <button className="menu-item" onClick={act(a.create)}>
        {tr("선택한 셀로 새 셀 스타일...")}
      </button>
    </div>
  );
}

export function CellStyleMenu(props: { actions: CellStyleActions }) {
  return (
    <Dropdown
      label={<span className="dd-big"><span className="ic">▣</span>{tr("셀 스타일")}</span>}
      title={tr("셀 스타일")}
      className="big-dd"
      panel={(close) => <CellStylePanel actions={props.actions} close={close} />}
    />
  );
}
