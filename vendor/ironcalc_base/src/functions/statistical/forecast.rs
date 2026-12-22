use std::rc::Rc;

use statrs::distribution::{ContinuousCDF, Normal};

use crate::ets::{self, Aggregation, EtsError, Fitted, Request};
use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

impl<'a> Model<'a> {
    // FORECAST(x, known_y's, known_x's) / FORECAST.LINEAR(x, known_y's, known_x's)
    // Returns the predicted y value for a given x using simple linear regression.
    fn fn_forecast_linear_impl(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let x = match self.get_number(&args[0], cell) {
            Ok(v) => v,
            Err(e) => return e,
        };

        let (_, _, values_y, values_x) = match self.fn_get_two_matrices(&args[1..], cell) {
            Ok(s) => s,
            Err(e) => return e,
        };

        let p = super::correl::paired(&values_x, &values_y);
        if p.n < 2.0 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "FORECAST requires at least two numeric data points".to_string(),
            );
        }
        let Some(slope) = p.slope() else {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "Division by zero in FORECAST: all x values are equal".to_string(),
            );
        };
        let result = p.mean_y + slope * (x - p.mean_x);

        if !result.is_finite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Numerical error in FORECAST".to_string(),
            );
        }

        CalcResult::Number(result)
    }

    pub(crate) fn fn_forecast(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.fn_forecast_linear_impl(args, cell)
    }

    pub(crate) fn fn_forecast_linear(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.fn_forecast_linear_impl(args, cell)
    }

    /// Numbers of a range or array argument (`None`: blank or text).
    fn ets_vector(&mut self, node: &Node, cell: CellReferenceIndex) -> Result<Vec<Option<f64>>, CalcResult> {
        match self.evaluate_node_in_context(node, cell) {
            CalcResult::Range { left, right } => self.values_from_range(left, right),
            CalcResult::Array(rows) => self.values_from_array(rows).map_err(|error| CalcResult::new_error(error, cell, "Error in array".to_string())),
            CalcResult::Number(v) => Ok(vec![Some(v)]),
            error @ CalcResult::Error { .. } => Err(error),
            _ => Err(CalcResult::new_error(Error::VALUE, cell, "Expected a range of numbers".to_string())),
        }
    }

    /// A whole-number option of the FORECAST.ETS functions; left out or empty: `default`.
    fn ets_option(&mut self, args: &[Node], at: usize, default: i64, cell: CellReferenceIndex) -> Result<i64, CalcResult> {
        match args.get(at) {
            None | Some(Node::EmptyArgKind) => Ok(default),
            Some(node) => Ok(self.get_number(node, cell)?.trunc() as i64),
        }
    }

    /// Fits the history `args[first]` (values) and `args[first + 1]` (timeline)
    /// with the options from `args[options]` on: seasonality (unless
    /// `!has_seasonality`), data completion, aggregation.
    fn ets_fit(&mut self, args: &[Node], first: usize, options: usize, has_seasonality: bool, cell: CellReferenceIndex) -> Result<Rc<Fitted>, CalcResult> {
        let num = |message: &str| CalcResult::new_error(Error::NUM, cell, message.to_string());
        let values = self.ets_vector(&args[first], cell)?;
        let times = self.ets_vector(&args[first + 1], cell)?;
        if values.len() != times.len() {
            return Err(CalcResult::new_error(Error::NA, cell, "Values and timeline have different sizes".to_string()));
        }
        let mut at = options;
        let period = if has_seasonality {
            let season = self.ets_option(args, at, 1, cell)?;
            if let Some(node) = args.get(at) {
                if !matches!(node, Node::EmptyArgKind) && self.get_number(node, cell)?.fract() != 0.0 {
                    return Err(num("Seasonality must be a whole number from 0 to 8760"));
                }
            }
            at += 1;
            match season {
                1 => None,
                s if (0..=ets::MAX_SEASON as i64).contains(&s) => Some(s as usize),
                _ => return Err(num("Seasonality must be a whole number from 0 to 8760")),
            }
        } else {
            None
        };
        let interpolate = match self.ets_option(args, at, 1, cell)? {
            0 => false,
            1 => true,
            _ => return Err(num("Data completion must be 0 or 1")),
        };
        // 3 is COUNTA; only numbers get this far, so it counts the same.
        let aggregation = match self.ets_option(args, at + 1, 0, cell)? {
            0 | 1 => Aggregation::Average,
            2 | 3 => Aggregation::Count,
            4 => Aggregation::Max,
            5 => Aggregation::Median,
            6 => Aggregation::Min,
            7 => Aggregation::Sum,
            _ => return Err(num("Aggregation must be a whole number from 0 to 7")),
        };
        ets::fitted(Request { values, times, period, interpolate, aggregation }).map_err(|e| {
            num(match e {
                EtsError::TooFewPoints => "FORECAST.ETS needs at least three points in time",
                EtsError::NoStep => "The timeline has no constant step",
                EtsError::TooManyMissing => "More than 30% of the timeline is missing",
                EtsError::SeasonTooLong => "The history is shorter than two seasons",
            })
        })
    }

    fn ets_result(value: f64, cell: CellReferenceIndex) -> CalcResult {
        if value.is_finite() {
            CalcResult::Number(value)
        } else {
            CalcResult::new_error(Error::NUM, cell, "Numerical error in FORECAST.ETS".to_string())
        }
    }

    // FORECAST.ETS(target_date, values, timeline, [seasonality], [data_completion], [aggregation])
    // The model and how it differs from Excel's: see `crate::ets`.
    pub(crate) fn fn_forecast_ets(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(3..=6).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let result = (|| {
            let target = self.get_number(&args[0], cell)?;
            let fit = self.ets_fit(args, 1, 3, true, cell)?;
            let h = fit.horizon(target).ok_or_else(|| {
                CalcResult::new_error(Error::NUM, cell, "The target is before the end of the timeline or too far after it".to_string())
            })?;
            Ok(Self::ets_result(fit.model.forecast(h), cell))
        })();
        result.unwrap_or_else(|e| e)
    }

    // FORECAST.ETS.CONFINT(target_date, values, timeline, [confidence_level], [seasonality], [data_completion], [aggregation])
    pub(crate) fn fn_forecast_ets_confint(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(3..=7).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let result = (|| {
            let num = |message: &str| CalcResult::new_error(Error::NUM, cell, message.to_string());
            let target = self.get_number(&args[0], cell)?;
            let level = match args.get(3) {
                None | Some(Node::EmptyArgKind) => 0.95,
                Some(node) => self.get_number(node, cell)?,
            };
            if !(level > 0.0 && level < 1.0) {
                return Err(num("The confidence level must be between 0 and 1"));
            }
            let fit = self.ets_fit(args, 1, 4, true, cell)?;
            let h = fit.horizon(target).ok_or_else(|| num("The target is before the end of the timeline or too far after it"))?;
            let normal = Normal::new(0.0, 1.0).map_err(|_| num("Failed to construct the normal distribution"))?;
            let z = super::guarded_inverse(|| normal.inverse_cdf(0.5 + level / 2.0));
            Ok(Self::ets_result(z * fit.model.standard_error(h), cell))
        })();
        result.unwrap_or_else(|e| e)
    }

    // FORECAST.ETS.SEASONALITY(values, timeline, [data_completion], [aggregation])
    // 1 when no season is found.
    pub(crate) fn fn_forecast_ets_seasonality(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=4).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        match self.ets_fit(args, 0, 2, false, cell) {
            Ok(fit) => CalcResult::Number(fit.model.period as f64),
            Err(e) => e,
        }
    }

    // FORECAST.ETS.STAT(values, timeline, statistic_type, [seasonality], [data_completion], [aggregation])
    pub(crate) fn fn_forecast_ets_stat(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(3..=6).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let result = (|| {
            let kind = self.get_number(&args[2], cell)?.trunc() as i64;
            if !(1..=8).contains(&kind) {
                return Err(CalcResult::new_error(Error::NUM, cell, "The statistic type must be from 1 to 8".to_string()));
            }
            let fit = self.ets_fit(args, 0, 3, true, cell)?;
            let m = &fit.model;
            let value = match kind {
                1 => m.alpha,
                2 => m.beta,
                3 => m.gamma,
                4 => m.mase,
                5 => m.smape,
                6 => m.mae,
                7 => m.rmse,
                _ => fit.timeline.step(),
            };
            Ok(Self::ets_result(value, cell))
        })();
        result.unwrap_or_else(|e| e)
    }
}
