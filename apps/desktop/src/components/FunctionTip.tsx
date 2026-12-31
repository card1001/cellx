// 수식을 입력하는 동안 편집기 아래에 뜨는 함수 인수 도움말.
import { useLayoutEffect, useRef, useState } from "react";
import { lookupFunction, signatureParts } from "../functions/catalog";
import type { Call } from "../functions/context";

interface Props {
  call: Call;
  arg: number;
  /** 도움말을 붙일 편집기. 셀을 가리지 않게 그 아래(자리가 없으면 위)에 둔다. */
  anchor(): HTMLElement | null;
  onPick(start: number, end: number): void;
}

export function FunctionTip({ call, arg, anchor, onPick }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [, setMoved] = useState(0);
  const spec = lookupFunction(call.name);

  useLayoutEffect(() => {
    const el = anchor();
    const tip = ref.current;
    if (!el || !tip) return;
    const r = el.getBoundingClientRect();
    const below = r.bottom + 2;
    const top = below + tip.offsetHeight > window.innerHeight ? r.top - tip.offsetHeight - 2 : below;
    tip.style.top = `${Math.max(0, top)}px`;
    tip.style.left = `${Math.max(0, Math.min(r.left, window.innerWidth - tip.offsetWidth - 4))}px`;
  });
  // 시트를 스크롤하면 편집기가 움직인다.
  useLayoutEffect(() => {
    const move = () => requestAnimationFrame(() => setMoved((n) => n + 1));
    window.addEventListener("scroll", move, true);
    window.addEventListener("wheel", move, { passive: true });
    window.addEventListener("resize", move);
    return () => {
      window.removeEventListener("scroll", move, true);
      window.removeEventListener("wheel", move);
      window.removeEventListener("resize", move);
    };
  }, []);

  if (!spec) return null;
  return (
    <div ref={ref} className="fn-tip" role="tooltip" onMouseDown={(e) => e.preventDefault()}>
      <b className="fn-tip-name">{spec.name}</b>(
      {signatureParts(spec, arg).map((p, i) => {
        const span = p.index === null ? undefined : call.args[p.index];
        return (
          <span key={i}>
            {i > 0 && ", "}
            <span
              className={`${p.index === arg ? "on" : ""} ${span ? "link" : ""}`}
              onClick={span ? () => onPick(span.start, span.end) : undefined}
            >
              {p.text}
            </span>
          </span>
        );
      })}
      )
    </div>
  );
}
