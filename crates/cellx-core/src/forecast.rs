//! 예측 시트 (데이터 → 예측 시트): a new sheet with a history, its forecast and
//! the confidence bounds as FORECAST.ETS formulas, and a line chart of them.
//!
//! The formulas are Excel's, so a saved file is recalculated by Excel with its
//! own model; CellX's model is described in `ironcalc_base::ets` and its values
//! are not equal to Excel's.

use ironcalc_base::ets::{self, Aggregation, EtsError, Series, Timeline};
use ironcalc_base::formatter::dates::{date_to_serial_number, excel_date_parts};
use ironcalc_base::formatter::lexer::is_likely_date_number_format;
use serde::{Deserialize, Serialize};

use crate::error::{CellxError, Result};
use crate::extras::{parse_range, ChartKind};
use crate::value::Scalar;
use crate::workbook::{CellRange, Workbook};

const MAX_HISTORY: usize = 100_000;
const MAX_STEPS: i64 = 10_000;
/// History points times forecast points: every formula reads the whole history.
const MAX_WORK: i64 = 20_000_000;

#[derive(Deserialize, Clone, Debug)]
pub struct ForecastOptions {
    /// One column or row of dates or numbers, e.g. `Sheet1!A1:A24`.
    pub timeline: String,
    /// The values beside it, of the same size.
    pub values: String,
    /// Last point to forecast: a number, `2026-12-31` or `2026-12-31 13:00`.
    pub end: String,
    /// Between 0 and 1.
    pub confidence: f64,
    /// Points in a season; `None`: found in the data, 0: no season.
    #[serde(default)]
    pub seasonality: Option<u32>,
}

/// What the dialog shows before the sheet is made.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ForecastInfo {
    /// Points of the history on its constant step.
    pub points: usize,
    /// How many of them were missing and are filled in.
    pub filled: usize,
    pub is_date: bool,
    pub last: String,
    /// A forecast end to start from: one season, or a quarter of the history.
    pub end: String,
    /// Season length found; 1: none.
    pub season: usize,
}

struct History {
    /// Points in ascending order, up to the last one that has a value.
    rows: Vec<(f64, Option<f64>)>,
    value_name: String,
    time_format: String,
    value_format: String,
    series: Series,
    is_date: bool,
}

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(CellxError::Calc(message.into()))
}

/// A point in time as the dialog shows it and [`parse_point`] reads it.
fn point_text(t: f64, is_date: bool) -> String {
    let seconds = (t.fract() * 86_400.0).round() as i64;
    let day = t.floor() as i64 + seconds / 86_400;
    let seconds = seconds % 86_400;
    match excel_date_parts(day) {
        Ok(d) if is_date => {
            let date = format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day());
            match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
                (0, 0, 0) => date,
                (h, m, 0) => format!("{date} {h:02}:{m:02}"),
                (h, m, s) => format!("{date} {h:02}:{m:02}:{s:02}"),
            }
        }
        _ => format!("{t}"),
    }
}

fn parse_point(text: &str) -> Option<f64> {
    let text = text.trim();
    if let Ok(n) = text.parse::<f64>() {
        return n.is_finite().then_some(n);
    }
    let (date, time) = text.split_once(' ').unwrap_or((text, ""));
    let parts: Vec<u32> = date.split(['-', '/']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [y, m, d] = parts[..] else { return None };
    let day = f64::from(date_to_serial_number(d, m, i32::try_from(y).ok()?).ok()?);
    if time.trim().is_empty() {
        return Some(day);
    }
    let parts: Vec<u32> = time.trim().split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let (h, m, s) = match parts[..] {
        [h, m] => (h, m, 0),
        [h, m, s] => (h, m, s),
        _ => return None,
    };
    (h < 24 && m < 60 && s < 60).then(|| day + f64::from(h * 3600 + m * 60 + s) / 86_400.0)
}

fn problem(e: EtsError) -> CellxError {
    CellxError::Calc(
        match e {
            EtsError::TooFewPoints => "예측하려면 값이 있는 시점이 3개 이상 필요합니다",
            EtsError::NoStep => "시간 표시줄의 간격이 일정하지 않습니다",
            EtsError::TooManyMissing => "시간 표시줄에서 빠진 시점이 30%를 넘습니다",
            EtsError::SeasonTooLong => "계절 길이의 두 배 이상인 기록이 필요합니다",
        }
        .into(),
    )
}

impl Workbook {
    /// A one-column or one-row range: its sheet and cells, without the part
    /// below or right of the sheet's data.
    fn line_of_cells(&self, sheet: u32, range: &str) -> Result<(u32, Vec<(i32, i32)>)> {
        let Some((name, r0, c0, r1, c1)) = parse_range(range) else {
            return fail(format!("데이터 범위가 올바르지 않습니다: {range}"));
        };
        let sheet = match name {
            None => sheet,
            Some(n) => match self.sheet_names().iter().position(|s| s.to_lowercase() == n.to_lowercase()) {
                Some(i) => i as u32,
                None => return fail(format!("시트를 찾을 수 없습니다: {n}")),
            },
        };
        if r0 != r1 && c0 != c1 {
            return fail("시간 표시줄과 값은 각각 한 열이나 한 행이어야 합니다");
        }
        let (last_row, last_col) = self.dimensions(sheet)?;
        let cells = if c0 == c1 {
            (r0..=r1.min(last_row.max(r0))).map(|r| (r, c0)).collect()
        } else {
            (c0..=c1.min(last_col.max(c0))).map(|c| (r0, c)).collect()
        };
        Ok((sheet, cells))
    }

    fn forecast_history(&self, sheet: u32, timeline: &str, values: &str) -> Result<History> {
        let size = |range: &str| parse_range(range).map(|(_, r0, c0, r1, c1)| i64::from(r1 - r0 + 1) * i64::from(c1 - c0 + 1));
        let (time_sheet, mut times) = self.line_of_cells(sheet, timeline)?;
        let (value_sheet, mut cells) = self.line_of_cells(sheet, values)?;
        if size(timeline) != size(values) {
            return fail("시간 표시줄과 값의 크기가 같아야 합니다");
        }
        let mut value_name = String::new();
        let is_text = |sheet: u32, at: Option<&(i32, i32)>| match at {
            Some((r, c)) => self.value(sheet, *r, *c).map(|v| matches!(v, Scalar::Text(_))),
            None => Ok(false),
        };
        if is_text(time_sheet, times.first())? || (is_text(value_sheet, cells.first())? && cells.len() > 1) {
            times.remove(0);
            let (r, c) = cells.remove(0);
            value_name = self.model().get_formatted_cell_value(value_sheet, r, c)?;
        }
        // Whole columns of different sheets end at different rows.
        let count = times.len().min(cells.len());
        if count > MAX_HISTORY {
            return fail(format!("기록은 {MAX_HISTORY}개까지 예측할 수 있습니다"));
        }
        let mut rows = Vec::with_capacity(count);
        let mut first = None;
        for ((tr, tc), (vr, vc)) in times.into_iter().zip(cells) {
            let t = match self.value(time_sheet, tr, tc)? {
                Scalar::Number(t) => t,
                Scalar::Empty => continue,
                _ => {
                    let cell = format!("{}{tr}", crate::refs::column_name(tc));
                    return fail(format!("시간 표시줄에는 날짜나 숫자만 있어야 합니다: {cell}"));
                }
            };
            let v = match self.value(value_sheet, vr, vc)? {
                Scalar::Number(v) => Some(v),
                Scalar::Error(e) => {
                    let cell = format!("{}{vr}", crate::refs::column_name(vc));
                    return fail(format!("값에 오류가 있습니다: {cell} ({e})"));
                }
                _ => None,
            };
            first.get_or_insert(((tr, tc), (vr, vc)));
            rows.push((t, v));
        }
        let Some(((tr, tc), (vr, vc))) = first else { return Err(problem(EtsError::TooFewPoints)) };
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        while rows.last().is_some_and(|r| r.1.is_none()) {
            rows.pop();
        }
        let (t, v): (Vec<_>, Vec<_>) = rows.iter().map(|(t, v)| (Some(*t), *v)).unzip();
        let series = Series::new(&v, &t, true, Aggregation::Average).map_err(problem)?;
        let time_format = self.model().get_style_for_cell(time_sheet, tr, tc)?.num_fmt;
        let value_format = self.model().get_style_for_cell(value_sheet, vr, vc)?.num_fmt;
        let is_date = is_likely_date_number_format(&time_format);
        Ok(History { rows, value_name, time_format, value_format, series, is_date })
    }

    /// Checks a timeline and its values, and suggests the options.
    pub fn forecast_info(&self, sheet: u32, timeline: &str, values: &str) -> Result<ForecastInfo> {
        let h = self.forecast_history(sheet, timeline, values)?;
        let points = h.series.values.len();
        let season = ets::fit_auto(&h.series.values).map_err(problem)?.period;
        let steps = if season > 1 { season } else { points.div_ceil(4) }.min((MAX_WORK / points as i64) as usize).clamp(1, MAX_STEPS as usize);
        let at = |i: usize| h.series.timeline.at(i as i64).map(|t| point_text(t, h.is_date)).unwrap_or_default();
        Ok(ForecastInfo { points, filled: h.series.filled, is_date: h.is_date, last: at(points - 1), end: at(points - 1 + steps), season })
    }

    /// Makes the forecast sheet (one undo step) and returns its index.
    pub fn forecast_sheet(&mut self, sheet: u32, o: &ForecastOptions) -> Result<u32> {
        self.book_guard()?;
        if !(o.confidence > 0.0 && o.confidence < 1.0) {
            return fail("신뢰 구간은 0%보다 크고 100%보다 작아야 합니다");
        }
        let h = self.forecast_history(sheet, &o.timeline, &o.values)?;
        let points = h.series.values.len();
        // In the formulas 1 means "detect", and 0 "no season".
        let season = match o.seasonality {
            None => 1,
            Some(0 | 1) => 0,
            Some(s) if s as usize > ets::MAX_SEASON => return fail(format!("계절 길이는 {}까지입니다", ets::MAX_SEASON)),
            Some(s) if points < 2 * s as usize => return Err(problem(EtsError::SeasonTooLong)),
            Some(s) => s,
        };
        let Some(end) = parse_point(&o.end) else { return fail("예측 종료가 올바르지 않습니다 (예: 2026-12-31 또는 숫자)") };
        let timeline: Timeline = h.series.timeline;
        let last = points as i64 - 1;
        let steps = timeline.position(end).map_or(0, |p| (p + 1e-6).floor() as i64 - last);
        if steps < 1 {
            let next = timeline.at(last + 1).map(|t| point_text(t, h.is_date)).unwrap_or_default();
            return fail(format!("예측 종료는 {next} 이후여야 합니다"));
        }
        if steps > MAX_STEPS || steps * points as i64 > MAX_WORK {
            return fail(format!("예측할 시점이 너무 많습니다: {steps}"));
        }

        let name = if h.value_name.trim().is_empty() { "값".to_string() } else { h.value_name.trim().to_string() };
        // The corner stays empty: that is what makes a chart take a first
        // column of numbers or dates as its categories.
        let mut cells: Vec<(i32, i32, String)> = vec![
            (1, 2, format!("'{name}")),
            (1, 3, format!("'예측({name})")),
            (1, 4, format!("'신뢰 하한({name})")),
            (1, 5, format!("'신뢰 상한({name})")),
        ];
        let history_end = h.rows.len() as i32 + 1;
        for (i, (t, v)) in h.rows.iter().enumerate() {
            let row = i as i32 + 2;
            cells.push((row, 1, format!("{t}")));
            if let Some(v) = v {
                cells.push((row, 2, format!("{v}")));
            }
        }
        // The lines of the forecast start at the last known value.
        for col in 3..=5 {
            cells.push((history_end, col, format!("=B{history_end}")));
        }
        let data = format!("$B$2:$B${history_end},$A$2:$A${history_end}");
        for i in 1..=steps {
            let row = history_end + i as i32;
            let Some(t) = timeline.at(last + i) else { return fail("예측 종료가 날짜 범위를 벗어났습니다") };
            let confint = format!("FORECAST.ETS.CONFINT(A{row},{data},{},{season},1)", o.confidence);
            cells.push((row, 1, format!("{t}")));
            cells.push((row, 3, format!("=FORECAST.ETS(A{row},{data},{season},1)")));
            cells.push((row, 4, format!("=C{row}-{confint}")));
            cells.push((row, 5, format!("=C{row}+{confint}")));
        }
        let end_row = history_end + steps as i32;

        let start = self.begin();
        self.um.new_sheet()?;
        let new = self.sheet_names().len() as u32 - 1;
        let taken: Vec<String> = self.sheet_names().iter().map(|n| n.to_uppercase()).collect();
        let title = std::iter::once("예측 시트".to_string())
            .chain((2..).map(|n| format!("예측 시트 {n}")))
            .find(|n| !taken.contains(&n.to_uppercase()))
            .unwrap_or_default();
        self.um.rename_sheet(new, &title)?;
        for (r, c, v) in &cells {
            self.write_input(new, *r, *c, v, true)?;
        }
        let area = |r0, c0, r1, c1| CellRange { r0, c0, r1, c1 }.area(new);
        self.um.update_range_style(&area(1, 1, 1, 5), "font.b", "true")?;
        self.um.update_range_style(&area(2, 1, end_row, 1), "num_fmt", &h.time_format)?;
        self.um.update_range_style(&area(2, 2, end_row, 5), "num_fmt", &h.value_format)?;
        self.um.set_columns_width(new, 1, 5, 120.0)?;
        let mut chart = self.new_chart(new, ChartKind::Line, CellRange { r0: 1, c0: 1, r1: end_row, c1: 5 });
        chart.series_in_rows = false;
        chart.anchor.width = 640.0;
        chart.anchor.height = 360.0;
        self.charts.push(chart);
        self.commit(start)?;
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Months from January 2023: a line with a season of four, in Sheet1!A1:B17.
    fn monthly() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let mut cells = vec![(1, 1, "월".to_string()), (1, 2, "매출".to_string())];
        for i in 0..16 {
            cells.push((i + 2, 1, format!("{}-{:02}-01", 2023 + i / 12, i % 12 + 1)));
            cells.push((i + 2, 2, value(i).to_string()));
        }
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn value(i: i32) -> i32 {
        100 + 2 * i + [10, -4, -9, 3][(i % 4) as usize]
    }

    fn options(end: &str) -> ForecastOptions {
        ForecastOptions { timeline: "A1:A17".into(), values: "B1:B17".into(), end: end.into(), confidence: 0.95, seasonality: None }
    }

    fn number(wb: &Workbook, sheet: u32, row: i32, col: i32) -> f64 {
        match wb.value(sheet, row, col).unwrap() {
            Scalar::Number(n) => n,
            other => panic!("{row},{col}: {other:?}"),
        }
    }

    #[test]
    fn monthly_history_gives_months_formulas_and_a_chart() {
        let mut wb = monthly();
        let info = wb.forecast_info(0, "A1:A17", "B1:B17").unwrap();
        assert_eq!(info, ForecastInfo { points: 16, filled: 0, is_date: true, last: "2024-04-01".into(), end: "2024-08-01".into(), season: 4 });
        // The end falls between two points: the forecast stops before it.
        let s = wb.forecast_sheet(0, &options("2024-08-20")).unwrap();
        assert_eq!(wb.sheet_names()[s as usize], "예측 시트");
        assert_eq!(wb.dimensions(s).unwrap(), (21, 5));
        let shown = |r, c| wb.model().get_formatted_cell_value(s, r, c).unwrap();
        assert_eq!((shown(1, 1).as_str(), shown(1, 2).as_str(), shown(1, 3).as_str()), ("", "매출", "예측(매출)"));
        assert_eq!(shown(18, 1), wb.model().get_formatted_cell_value(0, 2, 1).unwrap().replace("2023-01", "2024-05"));
        assert_eq!(wb.input(s, 18, 3).unwrap(), "=FORECAST.ETS(A18,$B$2:$B$17,$A$2:$A$17,1,1)");
        assert_eq!(wb.input(s, 18, 4).unwrap(), "=C18-FORECAST.ETS.CONFINT(A18,$B$2:$B$17,$A$2:$A$17,0.95,1,1)");
        assert_eq!(number(&wb, s, 17, 5), f64::from(value(15)));
        for i in 16..20 {
            for col in 3..=5 {
                assert!((number(&wb, s, i + 2, col) - f64::from(value(i))).abs() < 1e-6);
            }
        }
        let chart = &wb.charts(s)[0];
        let data = wb.chart_data(chart.id).unwrap();
        assert_eq!((data.categories.len(), data.series.len()), (20, 4));
        assert_eq!((data.series[0].values[16], data.series[1].values[14]), (None, None));
        assert_eq!(data.series[1].values[15], Some(f64::from(value(15))));

        wb.undo().unwrap();
        assert_eq!(wb.sheet_names().len(), 1);
        wb.redo().unwrap();
        assert_eq!((wb.sheet_names().len(), wb.charts(s).len()), (2, 1));
        assert!((number(&wb, s, 18, 3) - f64::from(value(16))).abs() < 1e-6);
    }

    #[test]
    fn numbers_gaps_and_a_manual_season() {
        let mut wb = Workbook::new().unwrap();
        let noise = [3, -2, 4, 0, -5, 1, 2, -1, -3, 5, 0, -4];
        // 2010 to 2021 with 2014 missing, newest first, no header.
        let cells: Vec<_> = (0..12)
            .rev()
            .filter(|i| *i != 4)
            .enumerate()
            .flat_map(|(row, i)| [(row as i32 + 1, 1, (2010 + i).to_string()), (row as i32 + 1, 2, (50 + 5 * i + noise[i as usize]).to_string())])
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        let info = wb.forecast_info(0, "A:A", "B:B").unwrap();
        assert_eq!((info.points, info.filled, info.is_date, info.last.as_str()), (12, 1, false, "2021"));
        let o = ForecastOptions { timeline: "A:A".into(), values: "B:B".into(), end: "2024".into(), confidence: 0.8, seasonality: Some(0) };
        let s = wb.forecast_sheet(0, &o).unwrap();
        assert_eq!(number(&wb, s, 2, 1), 2010.0);
        assert_eq!(wb.dimensions(s).unwrap(), (15, 5));
        let half = |wb: &Workbook, row| number(wb, s, row, 5) - number(wb, s, row, 3);
        assert!(half(&wb, 13) > 0.0 && half(&wb, 15) > half(&wb, 13));
        assert!((half(&wb, 14) - (number(&wb, s, 14, 3) - number(&wb, s, 14, 4))).abs() < 1e-9);
        // The history in the new sheet feeds the formulas.
        let before = number(&wb, s, 13, 3);
        wb.set_input(s, 12, 2, "500").unwrap();
        assert!((number(&wb, s, 13, 3) - before).abs() > 1e-6);
    }

    #[test]
    fn formulas_and_chart_survive_xlsx() {
        let mut wb = monthly();
        let s = wb.forecast_sheet(0, &options("2024-06-01")).unwrap();
        let path = crate::project::new_work_dir().unwrap().join("forecast.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        back.recalc().unwrap();
        assert_eq!(back.input(s, 19, 5).unwrap(), wb.input(s, 19, 5).unwrap());
        assert!((number(&back, s, 19, 3) - f64::from(value(17))).abs() < 1e-6);
        assert_eq!(back.charts(s)[0].kind, ChartKind::Line);
    }

    #[test]
    fn refusals() {
        let mut wb = monthly();
        let mut refused = |o: ForecastOptions| {
            assert!(wb.forecast_sheet(0, &o).is_err(), "{o:?}");
            assert_eq!(wb.sheet_names().len(), 1);
        };
        refused(options("2024-04-30"));
        refused(options("나중"));
        refused(options("9000-01-01"));
        refused(ForecastOptions { confidence: 1.0, ..options("2024-08-01") });
        refused(ForecastOptions { seasonality: Some(9), ..options("2024-08-01") });
        refused(ForecastOptions { values: "B1:B16".into(), ..options("2024-08-01") });
        refused(ForecastOptions { values: "A1:B17".into(), ..options("2024-08-01") });
        refused(ForecastOptions { timeline: "없는시트!A1:A17".into(), ..options("2024-08-01") });
        refused(ForecastOptions { timeline: "B1:B17".into(), values: "A1:A17".into(), ..options("2024-08-01") });
        wb.set_input(0, 5, 1, "사월").unwrap();
        assert!(wb.forecast_info(0, "A1:A17", "B1:B17").is_err());
        wb.set_input(0, 5, 1, "2023-04-01").unwrap();
        wb.set_input(0, 5, 2, "=1/0").unwrap();
        assert!(wb.forecast_info(0, "A1:A17", "B1:B17").is_err());
    }

    #[test]
    fn points_read_back_as_shown() {
        assert_eq!(point_text(45292.0, true), "2024-01-01");
        assert_eq!(point_text(45292.5, true), "2024-01-01 12:00");
        assert_eq!(point_text(2024.0, false), "2024");
        for t in ["2024-01-01", "2024-01-01 07:30", "2024-01-01 07:30:15"] {
            assert_eq!(point_text(parse_point(t).unwrap(), true), t);
        }
        assert_eq!(parse_point("2024/1/1"), Some(45292.0));
        assert_eq!(parse_point("2024-13-01"), None);
        assert_eq!(parse_point("2024-01-01 25:00"), None);
    }
}
