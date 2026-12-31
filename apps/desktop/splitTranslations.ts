// 빌드에서 src/i18n.ts의 번역 사전을 언어별 파일로 나눈다. 처음 여는 화면은 한국어라
// 사전이 필요 없고, 다른 언어는 고른 언어 것만 읽는다(`loadLocale`). 개발 서버와 테스트는
// i18n.ts를 그대로 쓴다. 사전에 새 번역을 더하는 방법은 달라지지 않는다.
import * as ts from "typescript";

type Dictionary = Record<string, string>;

export const DICTIONARIES: Record<string, string> = {
  english: "en-US",
  japanese: "ja-JP",
  simplifiedChinese: "zh-CN",
  traditionalChinese: "zh-TW",
};

const PREFIX = "virtual:cellx-i18n/";

/** The dictionaries of `i18n.ts`, and its code without them. */
export function splitDictionaries(code: string): { code: string; dictionaries: Record<string, Dictionary> } {
  const source = ts.createSourceFile("i18n.ts", code, ts.ScriptTarget.Latest, true);
  const dictionaries: Record<string, Dictionary> = {};
  for (const name of Object.keys(DICTIONARIES)) dictionaries[name] = {};
  const cuts: [from: number, to: number, instead: string][] = [];
  const take = (name: string, value: ts.Expression) => {
    if (!ts.isObjectLiteralExpression(value)) throw new Error(`i18n.ts: ${name}의 번역은 객체 리터럴이어야 합니다`);
    for (const p of value.properties) {
      const plain = ts.isPropertyAssignment(p) && (ts.isStringLiteral(p.name) || ts.isIdentifier(p.name)) && ts.isStringLiteralLike(p.initializer);
      if (!plain) throw new Error(`i18n.ts: 번역은 "원문": "번역" 꼴이어야 합니다: ${p.getText(source).slice(0, 80)}`);
      dictionaries[name][(p.name as ts.StringLiteral).text] = (p.initializer as ts.StringLiteral).text;
    }
  };
  for (const s of source.statements) {
    if (ts.isVariableStatement(s)) {
      const d = s.declarationList.declarations[0];
      const name = d.name.getText(source);
      if (!(name in DICTIONARIES) || !d.initializer) continue;
      take(name, d.initializer);
      cuts.push([d.initializer.getStart(source), d.initializer.end, "{}"]);
    } else if (ts.isExpressionStatement(s) && ts.isCallExpression(s.expression) && s.expression.expression.getText(source) === "Object.assign") {
      const [target, ...values] = s.expression.arguments;
      const name = target.getText(source);
      if (!(name in DICTIONARIES)) continue;
      for (const v of values) take(name, v);
      cuts.push([s.getStart(source), s.end, ""]);
    }
  }
  let out = "";
  let at = 0;
  for (const [from, to, instead] of cuts) {
    out += code.slice(at, from) + instead;
    at = to;
  }
  return { code: out + code.slice(at), dictionaries };
}

export function splitTranslations() {
  let dictionaries: Record<string, Dictionary> = {};
  return {
    name: "cellx-split-translations",
    apply: "build" as const,
    enforce: "pre" as const,
    resolveId: (id: string) => (id.startsWith(PREFIX) ? `\0${id}` : undefined),
    load(id: string) {
      if (!id.startsWith(`\0${PREFIX}`)) return undefined;
      return `export default ${JSON.stringify(dictionaries[id.slice(PREFIX.length + 1)])};`;
    },
    transform(code: string, id: string) {
      if (!/[\\/]src[\\/]i18n\.ts$/.test(id)) return undefined;
      const split = splitDictionaries(code);
      dictionaries = split.dictionaries;
      const loaders = Object.entries(DICTIONARIES).map(([name, locale]) => `"${locale}": () => import("${PREFIX}${name}")`);
      return { code: `${split.code}\nObject.assign(dictionaryFiles, { ${loaders.join(", ")} });\n`, map: null };
    },
  };
}
