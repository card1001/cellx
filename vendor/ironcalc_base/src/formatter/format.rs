
use crate::{
    locale::Locale,
    number_format::{parse_finite_number, to_precision},
};

use super::{
    dates::date_to_serial_number,
    parser::{ParsePart, Parser, TextToken},
};

pub struct Formatted {
    pub color: Option<i32>,
    pub text: String,
    pub error: Option<String>,
}

/// Returns the vector of chars of the fractional part of a *positive* number:
/// 3.1415926 ==> ['1', '4', '1', '5', '9', '2', '6']
fn get_fract_part(value: f64, precision: i32, int_len: usize) -> Vec<char> {
    let b = format!("{:.1$}", value.fract(), precision as usize)
        .chars()
        .collect::<Vec<char>>();
    let l = b.len() - 1;
    let mut last_non_zero = b.len() - 1;
    for i in 0..l {
        if b[l - i] != '0' {
            last_non_zero = l - i + 1;
            break;
        }
    }
    if last_non_zero < 2 {
        return vec![];
    }
    let max_len = if int_len > 15 {
        2_usize
    } else {
        15_usize - int_len + 1
    };
    let last_non_zero = usize::min(last_non_zero, max_len + 1);
    b[2..last_non_zero].to_vec()
}

/// Return true if we need to add a separator in position digit_index
/// It normally happens if if digit_index -1 is 3, 6, 9,... digit_index ≡ 1 mod 3
fn use_group_separator(use_thousands: bool, digit_index: i32, group_sizes: &str) -> bool {
    if use_thousands {
        if group_sizes == "#,##0.###" {
            if digit_index > 1 && (digit_index - 1) % 3 == 0 {
                return true;
            }
        } else if group_sizes == "#,##,##0.###"
            && (digit_index == 3 || (digit_index > 3 && digit_index % 2 == 0))
        {
            return true;
        }
    }
    false
}

pub fn format_number(value_original: f64, format: &str, locale: &Locale) -> Formatted {
    let mut parser = Parser::new(format);
    parser.parse();
    let parts = parser.parts;
    // There are four parts:
    // 1) Positive numbers
    // 2) Negative numbers
    // 3) Zero
    // 4) Text
    // If you specify only one section of format code, the code in that section is used for all numbers.
    // If you specify two sections of format code, the first section of code is used
    // for positive numbers and zeros, and the second section of code is used for negative numbers.
    // When you skip code sections in your number format,
    // you must include a semicolon for each of the missing sections of code.
    // You can use the ampersand (&) text operator to join, or concatenate, two values.
    let mut value = value_original;
    let part;
    // CellX: sections with conditions ([<10], [>=100]…) are picked by them
    // rather than by sign. A first section whose condition fails leaves the
    // second (whose own condition, if any, must hold) and then the third; with
    // no section left, Excel shows the number in General format.
    fn condition(p: &ParsePart) -> Option<&(super::lexer::Compare, f64)> {
        match p {
            ParsePart::Number(n) => n.condition.as_ref(),
            _ => None,
        }
    }
    if parts.iter().take(2).any(|p| condition(p).is_some()) {
        let holds = |c: &(super::lexer::Compare, f64)| {
            use super::lexer::Compare::*;
            match c.0 {
                Equal => value == c.1,
                NotEqual => value != c.1,
                LessThan => value < c.1,
                GreaterThan => value > c.1,
                LessOrEqualThan => value <= c.1,
                GreaterOrEqualThan => value >= c.1,
            }
        };
        let first = condition(&parts[0]).map_or(value >= 0.0, holds);
        let chosen = if first {
            Some(0)
        } else if parts.len() >= 2 {
            match condition(&parts[1]) {
                Some(c) if holds(c) => Some(1),
                Some(_) if parts.len() >= 3 => Some(2),
                Some(_) => None,
                None => Some(1),
            }
        } else {
            None
        };
        let Some(index) = chosen else {
            return format_number(value_original, "General", locale);
        };
        // A section reached by a condition shows the number without its sign
        // when it is a later section, as the negative section does.
        if index > 0 && value < 0.0 {
            value = -value;
        }
        part = &parts[index];
        return format_part(part, value, locale);
    }
    match parts.len() {
        1 => {
            part = &parts[0];
        }
        2 => {
            if value >= 0.0 {
                part = &parts[0]
            } else {
                value = -value;
                part = &parts[1];
            }
        }
        3 => {
            if value > 0.0 {
                part = &parts[0]
            } else if value < 0.0 {
                value = -value;
                part = &parts[1];
            } else {
                value = 0.0;
                part = &parts[2];
            }
        }
        4 => {
            if value > 0.0 {
                part = &parts[0]
            } else if value < 0.0 {
                value = -value;
                part = &parts[1];
            } else {
                value = 0.0;
                part = &parts[2];
            }
        }
        _ => {
            return Formatted {
                text: "#VALUE!".to_owned(),
                color: None,
                error: Some("Too many parts".to_owned()),
            };
        }
    }
    format_part(part, value, locale)

}

/// Formats `value` (already without the sign when its section shows none) by one section.
fn format_part(part: &ParsePart, value: f64, locale: &Locale) -> Formatted {
    let mut value = value;
    match part {
        ParsePart::Error(..) => Formatted {
            text: "#VALUE!".to_owned(),
            color: None,
            error: Some("Problem parsing format string".to_owned()),
        },
        ParsePart::General(..) => {
            // FIXME: This is "General formatting"
            // We should have different codepaths for general formatting and errors
            let value_abs = value.abs();
            // CellX: General shows a number in 11 characters: 0.000000001 still
            // fits, 0.0000000015 does not and is 1.5E-09 (Apache POI
            // GeneralFormatTests).
            let fits_eleven = (1.0e-9..1.0e-8).contains(&value_abs) && {
                let t = format!("{value_abs:.10}");
                t.trim_end_matches('0').len() <= 11
            };
            if fits_eleven || (1.0e-8..1.0e+11).contains(&value_abs) {
                // CellX: at most 15 significant digits, so that the binary
                // noise past them does not show (12345678.123456, not
                // 12345678.123455999).
                let int_digits = if value_abs < 1.0 { 0 } else { value_abs.log10().floor() as i32 + 1 };
                let decimals = (15 - int_digits).clamp(0, if fits_eleven { 10 } else { 9 }) as usize;
                let mut text = format!("{value:.decimals$}");
                if text.contains('.') {
                    text = text.trim_end_matches('0').trim_end_matches('.').to_string();
                }
                if locale.numbers.symbols.decimal != "." {
                    text = text.replace('.', &locale.numbers.symbols.decimal.to_string());
                }
                Formatted {
                    text,
                    color: None,
                    error: None,
                }
            } else {
                if value_abs == 0.0 {
                    return Formatted {
                        text: "0".to_string(),
                        color: None,
                        error: None,
                    };
                }
                let exponent = value_abs.log10().floor();
                value /= 10.0_f64.powf(exponent);
                let sign = if exponent < 0.0 { '-' } else { '+' };
                let s = format!("{value:.5}");
                let mut text = format!(
                    "{}E{}{:02}",
                    s.trim_end_matches('0').trim_end_matches('.'),
                    sign,
                    exponent.abs()
                );
                if locale.numbers.symbols.decimal != "." {
                    text = text.replace('.', &locale.numbers.symbols.decimal.to_string());
                }
                Formatted {
                    text,
                    color: None,
                    error: None,
                }
            }
        }
        ParsePart::Date(p) => {
            let tokens = &p.tokens;
            // CellX: the 1904 date system shows negative dates as "-" and the
            // date of the absolute value.
            let negative_1904 = value < 0.0 && crate::formatter::dates::date_system_offset() != 0;
            let value = if negative_1904 { -value } else { value };
            let mut text = if negative_1904 { "-".to_string() } else { "".to_string() };
            // CellX: Excel rounds to the shown precision (whole seconds, or the
            // "ss.0" digits) before taking the value apart, so 18:57:59.6 is 18:58.
            let fraction_digits = tokens
                .iter()
                .map(|t| match t {
                    TextToken::SecondFraction(n) => (*n).min(3),
                    _ => 0,
                })
                .max()
                .unwrap_or(0);
            let unit = 10i64.pow(fraction_digits);
            let units = (value * 86400.0 * unit as f64).round() as i64;
            let whole_seconds = units.div_euclid(unit);
            let second_fraction = units.rem_euclid(unit);
            let serial = whole_seconds.div_euclid(86400);
            if value >= 0.0 && serial > crate::constants::MAXIMUM_DATE_SERIAL_NUMBER as i64 {
                return Formatted {
                    text: "#VALUE!".to_owned(),
                    color: None,
                    error: Some(format!("Invalid date value: '{value}'")),
                };
            }
            let second_of_day = whole_seconds.rem_euclid(86400);
            let hours = (second_of_day / 3600) as f64;
            let minutes = ((second_of_day / 60) % 60) as f64;
            let seconds = (second_of_day % 60) as f64;
            let date = crate::formatter::dates::excel_date_parts(serial).ok();
            for token in tokens {
                match token {
                    TextToken::Literal(c) => {
                        text = format!("{text}{c}");
                    }
                    TextToken::Text(t) => {
                        text = format!("{text}{t}");
                    }
                    TextToken::Ghost(_) => {
                        // we just leave a whitespace
                        // This is what the TEXT function does
                        text = format!("{text} ");
                    }
                    TextToken::Spacer(_) => {
                        // we just leave a whitespace
                        // This is what the TEXT function does
                        text = format!("{text} ");
                    }
                    TextToken::Raw => {
                        text = format!("{text}{value}");
                    }
                    TextToken::Digit(_) => {}
                    TextToken::Period => {}
                    TextToken::Day => match date {
                        Some(date) => {
                            let day = date.day() as usize;
                            text = format!("{text}{day}");
                        }
                        None => {
                            return Formatted {
                                text: "#VALUE!".to_owned(),
                                color: None,
                                error: Some(format!("Invalid date value: '{value}'")),
                            }
                        }
                    },
                    TextToken::DayPadded => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let day = date.day() as usize;
                        text = format!("{text}{day:02}");
                    }
                    TextToken::DayNameShort => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let mut day = date.weekday().number_from_monday() as usize;
                        if day == 7 {
                            day = 0;
                        }
                        text = format!("{}{}", text, locale.dates.day_names_short[day]);
                    }
                    TextToken::DayName => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let mut day = date.weekday().number_from_monday() as usize;
                        if day == 7 {
                            day = 0;
                        }
                        text = format!("{}{}", text, locale.dates.day_names[day]);
                    }
                    TextToken::Month => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        text = format!("{text}{month}");
                    }
                    TextToken::MonthPadded => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        text = format!("{text}{month:02}");
                    }
                    TextToken::MonthNameShort => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        text = format!("{}{}", text, locale.dates.months_short[month - 1]);
                    }
                    TextToken::MonthName => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        text = format!("{}{}", text, locale.dates.months[month - 1]);
                    }
                    TextToken::MonthLetter => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        let months_letter = &locale.dates.months_letter[month - 1];
                        text = format!("{text}{months_letter}");
                    }
                    TextToken::YearShort => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        text = format!("{}{}", text, format!("{:02}", date.year().rem_euclid(100)));
                    }
                    TextToken::Year => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        text = format!("{}{}", text, date.year());
                    }
                    TextToken::Hour => {
                        let mut hour = hours as i32;
                        if p.use_ampm {
                            if hour == 0 {
                                hour = 12;
                            } else if hour > 12 {
                                hour -= 12;
                            }
                        }
                        text = format!("{text}{hour}");
                    }
                    TextToken::HourPadded => {
                        let mut hour = hours as i32;
                        if p.use_ampm {
                            if hour == 0 {
                                hour = 12;
                            } else if hour > 12 {
                                hour -= 12;
                            }
                        }
                        text = format!("{text}{hour:02}");
                    }
                    TextToken::Second => {
                        let second = seconds as i32;
                        text = format!("{text}{second}");
                    }
                    TextToken::SecondPadded => {
                        let second = seconds as i32;
                        text = format!("{text}{second:02}");
                    }
                    TextToken::AMPM => {
                        let ampm = if hours < 12.0 { "AM" } else { "PM" };
                        text = format!("{text}{ampm}");
                    }
                    TextToken::ExponentMark(_) => {}
                    TextToken::AMPMLetter(upper) => {
                        let letter = match (hours < 12.0, upper) {
                            (true, true) => 'A',
                            (true, false) => 'a',
                            (false, true) => 'P',
                            (false, false) => 'p',
                        };
                        text.push(letter);
                    }
                    TextToken::Minute => {
                        let minute = minutes as i32;
                        text = format!("{text}{minute}");
                    }
                    TextToken::MinutePadded => {
                        let minute = minutes as i32;
                        text = format!("{text}{minute:02}");
                    }
                    TextToken::ElapsedHour => {
                        let hour = whole_seconds.div_euclid(3600);
                        text = format!("{text}{hour}");
                    }
                    TextToken::ElapsedHourPadded => {
                        let hour = whole_seconds.div_euclid(3600);
                        text = format!("{text}{hour:02}");
                    }
                    TextToken::ElapsedMinute => {
                        let minute = whole_seconds.div_euclid(60);
                        text = format!("{text}{minute}");
                    }
                    TextToken::ElapsedMinutePadded => {
                        let minute = whole_seconds.div_euclid(60);
                        text = format!("{text}{minute:02}");
                    }
                    TextToken::ElapsedSecond => {
                        let second = whole_seconds;
                        text = format!("{text}{second}");
                    }
                    TextToken::ElapsedSecondPadded => {
                        let second = whole_seconds;
                        text = format!("{text}{second:02}");
                    }
                    TextToken::SecondFraction(n) => {
                        let shown = (*n).min(3);
                        let digits = format!("{:0width$}", second_fraction, width = fraction_digits as usize);
                        let mut part: String = digits.chars().take(shown as usize).collect();
                        while (part.len() as u32) < *n {
                            part.push('0');
                        }
                        text = format!("{text}{}{part}", locale.numbers.symbols.decimal);
                    }
                }
            }
            Formatted {
                text,
                color: p.color,
                error: None,
            }
        }
        ParsePart::Number(p) => {
            if let Some(text) = format_scientific(p, value, locale) {
                return Formatted {
                    text,
                    color: p.color,
                    error: None,
                };
            }
            if let Some(text) = format_fraction(p, value) {
                return Formatted {
                    text,
                    color: p.color,
                    error: None,
                };
            }
            let mut text = "".to_string();
            if let Some(c) = p.currency {
                text = format!("{c}");
            }
            let tokens = &p.tokens;
            value = value * 100.0_f64.powi(p.percent) / (1000.0_f64.powi(p.comma));
            // p.precision is the number of significant digits _after_ the decimal point
            value = to_precision(
                value,
                (p.precision as usize) + format!("{}", value.abs().floor()).len(),
            );
            let mut value_abs = value.abs();
            let mut exponent_part: Vec<char> = vec![];
            let mut exponent_is_negative = value_abs < 10.0;
            if p.is_scientific {
                if value_abs == 0.0 {
                    exponent_part = vec!['0'];
                    exponent_is_negative = false;
                } else {
                    // CellX: scientific formats, engineering ones included, are
                    // shown by `format_scientific`; this path is not reached for them.
                    let exponent = value_abs.log10().floor();
                    exponent_part = format!("{}", exponent.abs()).chars().collect();
                    value /= 10.0_f64.powf(exponent);
                    value = to_precision(value, 15);
                    value_abs = value.abs();
                }
            }
            let l_exp = exponent_part.len() as i32;
            let int_number = if p.precision == 0 {
                value_abs.round()
            } else {
                value_abs.floor()
            };
            let mut int_part: Vec<char> = format!("{}", int_number).chars().collect();
            if int_number as i64 == 0 {
                int_part = vec![];
            }
            let fract_part = get_fract_part(value_abs, p.precision, int_part.len());
            // ln is the number of digits of the integer part of the value
            let ln = int_part.len() as i32;
            // digit count is the number of digit tokens ('0', '?' and '#') to the left of the decimal point
            let digit_count = p.digit_count;
            // digit_index points to the digit index in value that we have already formatted
            let mut digit_index = 0;

            let symbols = &locale.numbers.symbols;
            let group_sizes = locale.numbers.decimal_formats.standard.to_owned();
            let group_separator = symbols.group.to_owned();
            let decimal_separator = symbols.decimal.to_owned();
            // There probably are better ways to check if a number at a given precision is negative :/
            // CellX: negative when the shown digits are not all zero; -1 with
            // `#,,` scaled to -1.23 and rounded to -1 still shows its sign.
            let is_negative =
                value < 0.0 && (value.abs() * 10.0_f64.powi(p.precision)).round() >= 1.0;
            let mut needs_period = false;

            for token in tokens {
                match token {
                    TextToken::Literal(c) => {
                        text = format!("{text}{c}");
                    }
                    TextToken::Text(t) => {
                        text = format!("{text}{t}");
                    }
                    TextToken::Ghost(_) => {
                        // we just leave a whitespace
                        // This is what the TEXT function does
                        text = format!("{text} ");
                    }
                    TextToken::Spacer(_) => {
                        // we just leave a whitespace
                        // This is what the TEXT function does
                        text = format!("{text} ");
                    }
                    TextToken::Raw => {
                        text = format!("{text}{value}");
                    }
                    TextToken::SecondFraction(_) => {}
                    TextToken::Period => {
                        // if !fract_part.is_empty() &&  {
                        //     text = format!("{text}{decimal_separator}");
                        // }
                        needs_period = true;
                    }
                    TextToken::Digit(digit) => {
                        if digit.number.is_integer() {
                            // 1. Integer part
                            let index = digit.index;
                            let number_index = ln - digit_count + index;
                            if index == 0 && is_negative {
                                text = format!("-{text}");
                            }
                            if ln <= digit_count {
                                // The number of digits is less or equal than the number of digit tokens
                                // i.e. the value is 123 and the format_code is ##### (ln = 3 and digit_count = 5)
                                if !(number_index < 0 && digit.kind == '#') {
                                    let c = if number_index < 0 {
                                        if digit.kind == '0' {
                                            '0'
                                        } else {
                                            // digit.kind = '?'
                                            ' '
                                        }
                                    } else {
                                        int_part[number_index as usize]
                                    };
                                    // CellX: group by the digits shown, padding
                                    // included (0,0000000 shows 01,234,567); a
                                    // `?` pad keeps the group's width with a space.
                                    let sep = if use_group_separator(
                                        p.use_thousands,
                                        digit_count - digit_index,
                                        &group_sizes,
                                    ) {
                                        if c == ' ' { " " } else { group_separator.as_str() }
                                    } else {
                                        ""
                                    };
                                    text = format!("{text}{c}{sep}");
                                }
                                digit_index += 1;
                            } else {
                                // The number is larger than the formatting code 12345 and 0##
                                // We just hit the first formatting digit (0 in the example above) so we write as many digits as we can (123 in the example)
                                for i in digit_index..number_index + 1 {
                                    let sep = if use_group_separator(
                                        p.use_thousands,
                                        ln - i,
                                        &group_sizes,
                                    ) {
                                        &group_separator
                                    } else {
                                        ""
                                    };
                                    text = format!("{}{}{}", text, int_part[i as usize], sep);
                                }
                                digit_index = number_index + 1;
                            }
                        } else if digit.number.is_decimal() {
                            // 2. After the decimal point
                            let index = digit.index as usize;
                            if index < fract_part.len() {
                                if needs_period {
                                    text = format!(
                                        "{}{}{}",
                                        text, decimal_separator, fract_part[index]
                                    );
                                } else {
                                    text = format!("{}{}", text, fract_part[index]);
                                }
                            } else if digit.kind == '0' {
                                if needs_period {
                                    text = format!("{text}{}0", decimal_separator);
                                } else {
                                    text = format!("{text}0");
                                }
                            } else if digit.kind == '?' {
                                text = format!("{text} ");
                            } else if digit.kind == '#' && needs_period {
                                // FIXME: This is what Excel does, but it transforms "3" into "3."
                                text = format!("{text}{}", decimal_separator);
                            }
                            needs_period = false;
                        } else if digit.number.is_exponent() {
                            // 3. Exponent part
                            let index = digit.index;
                            if index == 0 {
                                if exponent_is_negative {
                                    text = format!("{text}E-");
                                } else if p.scientific_minus {
                                    text = format!("{text}E");
                                } else {
                                    text = format!("{text}E+");
                                }
                            }
                            let number_index = l_exp - (p.exponent_digit_count - index);
                            if l_exp <= p.exponent_digit_count {
                                if !(number_index < 0 && digit.kind == '#') {
                                    let c = if number_index < 0 {
                                        if digit.kind == '?' {
                                            ' '
                                        } else {
                                            '0'
                                        }
                                    } else {
                                        exponent_part[number_index as usize]
                                    };

                                    text = format!("{text}{c}");
                                }
                            } else {
                                for i in 0..number_index + 1 {
                                    text = format!("{}{}", text, exponent_part[i as usize]);
                                }
                                digit_index += number_index + 1;
                            }
                        }
                    }
                    // Date tokens should not be present
                    TextToken::Day => {}
                    TextToken::DayPadded => {}
                    TextToken::DayNameShort => {}
                    TextToken::DayName => {}
                    TextToken::Month => {}
                    TextToken::MonthPadded => {}
                    TextToken::MonthNameShort => {}
                    TextToken::MonthName => {}
                    TextToken::MonthLetter => {}
                    TextToken::YearShort => {}
                    TextToken::Year => {}
                    TextToken::Hour => {}
                    TextToken::HourPadded => {}
                    TextToken::Minute => {}
                    TextToken::MinutePadded => {}
                    TextToken::Second => {}
                    TextToken::SecondPadded => {}
                    TextToken::AMPM | TextToken::AMPMLetter(_) | TextToken::ExponentMark(_) => {}
                    TextToken::ElapsedHour => {}
                    TextToken::ElapsedHourPadded => {}
                    TextToken::ElapsedMinute => {}
                    TextToken::ElapsedMinutePadded => {}
                    TextToken::ElapsedSecond => {}
                    TextToken::ElapsedSecondPadded => {}
                }
            }
            Formatted {
                text,
                color: p.color,
                error: None,
            }
        }
    }
}

/// CellX: scientific formats (`0.00E+00`, `##0.0E+0`, `0.0e-0`). With more
/// than one integer digit the exponent is a multiple of their number
/// (engineering notation: `##0.0E+0` shows 12.3E+3). The exponent's letter
/// goes where it is written and its sign before its first digit, so
/// literals between them stay in place (`#.#|E+|#` shows 1.2|E|+5). Percent
/// signs and commas after the digits stay as they are: they do not scale a
/// number shown with an exponent (Apache POI NumberFormatApproxTests).
fn format_scientific(p: &super::parser::NumberPart, value: f64, locale: &Locale) -> Option<String> {
    if !p.is_scientific {
        return None;
    }
    let tokens = &p.tokens;
    let mark = tokens.iter().position(|t| matches!(t, TextToken::ExponentMark(_)))?;
    let digits = |pred: fn(&super::parser::Digit) -> bool| -> Vec<char> {
        tokens
            .iter()
            .filter_map(|t| match t {
                TextToken::Digit(d) if pred(d) => Some(d.kind),
                _ => None,
            })
            .collect()
    };
    let int_kinds = digits(|d| d.number.is_integer());
    let dec_kinds = digits(|d| d.number.is_decimal());
    let n = int_kinds.len() as i32;
    let d = dec_kinds.len();
    let step = n.max(1);
    let v = value.abs();
    let round = |m: f64| -> f64 {
        let f = 10f64.powi(d as i32);
        (m * f).round() / f
    };
    let (mut e, mut m) = (0i32, 0.0);
    if v != 0.0 && v.is_finite() {
        e = (v.log10().floor() as i32).div_euclid(step) * step;
        m = round(v / 10f64.powi(e));
        if m >= 10f64.powi(step) {
            e += step;
            m = round(v / 10f64.powi(e));
        } else if m < 1.0 && n > 0 {
            e -= step;
            m = round(v / 10f64.powi(e));
        }
    }
    let shown = format!("{m:.d$}");
    let (int_text, frac_text) = shown.split_once('.').unwrap_or((shown.as_str(), ""));
    // A zero mantissa shows its zero digits (Excel: 0 in `####.##E+0` is "0000.").
    let int_text = if m == 0.0 { "" } else { int_text.trim_start_matches('0') };
    let int_digits: Vec<char> = int_text.chars().collect();
    let frac: Vec<char> = frac_text.chars().collect();
    let last_nonzero = frac.iter().rposition(|c| *c != '0').map_or(0, |i| i + 1);
    let group = locale.numbers.symbols.group.as_str();
    let decimal = locale.numbers.symbols.decimal.as_str();
    let exp_text = e.unsigned_abs().to_string();
    let exp_digits: Vec<char> = exp_text.chars().collect();
    let exp_count = tokens[mark..].iter().filter(|t| matches!(t, TextToken::Digit(_))).count();

    let mut text = String::new();
    if value < 0.0 && m != 0.0 {
        text.push('-');
    }
    let (mut int_i, mut dec_i, mut exp_i) = (0usize, 0usize, 0usize);
    let mut letter_written = false;
    for token in tokens {
        match token {
            TextToken::Literal(c) => text.push(*c),
            TextToken::Text(t) => text.push_str(t),
            TextToken::Ghost(_) | TextToken::Spacer(_) => text.push(' '),
            TextToken::Period => text.push_str(decimal),
            TextToken::ExponentMark(upper) => {
                text.push(if *upper { 'E' } else { 'e' });
                letter_written = true;
            }
            TextToken::Digit(digit) if digit.number.is_integer() => {
                // Right-aligned; a missing digit is 0 for `0` (and for every
                // digit of a zero mantissa), a space for `?`, nothing for `#`.
                let from_right = n as usize - 1 - int_i;
                let at = int_digits.len() as i64 - 1 - from_right as i64;
                if int_i == 0 && at > 0 {
                    for (k, c) in int_digits[..at as usize].iter().enumerate() {
                        text.push(*c);
                        let left = int_digits.len() - 1 - k;
                        if p.use_thousands && left % 3 == 0 {
                            text.push_str(group);
                        }
                    }
                }
                let c = if at >= 0 {
                    Some(int_digits[at as usize])
                } else {
                    match digit.kind {
                        _ if m == 0.0 || digit.kind == '0' => Some('0'),
                        '?' => Some(' '),
                        _ => None,
                    }
                };
                if let Some(c) = c {
                    text.push(c);
                    if p.use_thousands && from_right > 0 && from_right % 3 == 0 {
                        text.push_str(if c == ' ' { " " } else { group });
                    }
                }
                int_i += 1;
            }
            TextToken::Digit(digit) if digit.number.is_decimal() => {
                let c = frac.get(dec_i).copied().unwrap_or('0');
                if dec_i < last_nonzero || digit.kind == '0' {
                    text.push(c);
                } else if digit.kind == '?' {
                    text.push(' ');
                }
                dec_i += 1;
            }
            TextToken::Digit(digit) => {
                if !letter_written {
                    continue;
                }
                if exp_i == 0 {
                    if e < 0 {
                        text.push('-');
                    } else if !p.scientific_minus {
                        text.push('+');
                    }
                }
                let at = exp_digits.len() as i64 - (exp_count - exp_i) as i64;
                if exp_i == 0 && at > 0 {
                    text.extend(&exp_digits[..at as usize]);
                }
                if at >= 0 {
                    text.push(exp_digits[at as usize]);
                } else {
                    match digit.kind {
                        '0' => text.push('0'),
                        '?' => text.push(' '),
                        _ => {}
                    }
                }
                exp_i += 1;
            }
            TextToken::Raw => text.push_str(&value.to_string()),
            _ => {}
        }
    }
    Some(text)
}

/// CellX: fraction formats (`# ?/?`, `# ??/16`, `?/?`). The last run of digit
/// tokens before the `/` is the numerator, the digit tokens before it the
/// whole number (none: an improper fraction), and the digits after the `/` the
/// denominator: digit tokens give the most digits it may have, literal digits
/// fix it. Returns None when the section is not a fraction.
///
/// What a whole number or a zero fraction hides follows Excel, as recorded in
/// Apache POI's NumberFormatTests: a zero fraction disappears, or becomes
/// spaces when a `?` keeps its width, unless the numerator has a `0`, which
/// shows 0/1; a zero whole number disappears with what separates it from the
/// fraction, unless a `0` shows it or a `?` keeps its width.
fn format_fraction(p: &super::parser::NumberPart, value: f64) -> Option<String> {
    if p.is_scientific || p.precision > 0 {
        return None;
    }
    let tokens = &p.tokens;
    let is_digit = |t: &TextToken| matches!(t, TextToken::Digit(_));
    let is_fixed = |t: &TextToken| matches!(t, TextToken::Literal(c) if c.is_ascii_digit());
    let slash = tokens.iter().enumerate().position(|(i, t)| {
        matches!(t, TextToken::Literal('/'))
            && tokens[..i].iter().any(is_digit)
            && tokens[i + 1..].iter().any(|t| is_digit(t) || is_fixed(t))
    })?;
    // Denominator: the first run of digits after the slash.
    let den_start = slash + 1 + tokens[slash + 1..].iter().position(|t| is_digit(t) || is_fixed(t))?;
    let den_len = tokens[den_start..]
        .iter()
        .take_while(|t| is_digit(t) || is_fixed(t))
        .count();
    let den_end = den_start + den_len; // exclusive
    let den_tokens = &tokens[den_start..den_end];
    // Numerator: the last run of digit tokens before the slash.
    let num_end = tokens[..slash].iter().rposition(is_digit)? + 1;
    let num_start = tokens[..num_end].iter().rposition(|t| !is_digit(t)).map_or(0, |i| i + 1);
    let int_end = tokens[..num_start].iter().rposition(is_digit).map(|i| i + 1);
    let int_start = tokens.iter().position(is_digit).unwrap_or(num_start);

    let kinds = |ts: &[TextToken]| -> Vec<char> {
        ts.iter()
            .filter_map(|t| match t {
                TextToken::Digit(d) => Some(d.kind),
                _ => None,
            })
            .collect()
    };
    let num_kinds = kinds(&tokens[num_start..num_end]);
    let int_kinds = int_end.map(|e| kinds(&tokens[int_start..e])).unwrap_or_default();
    let fixed: Option<u64> = if den_tokens.first().is_some_and(is_fixed) {
        let digits: String = den_tokens
            .iter()
            .map(|t| match t {
                TextToken::Literal(c) => *c,
                _ => '0',
            })
            .collect();
        digits.parse().ok().filter(|d| *d > 0)
    } else {
        None
    };
    let den_digits = den_tokens.len().min(5) as u32;

    let v = (value.abs() * 100.0_f64.powi(p.percent) / 1000.0_f64.powi(p.comma)).min(1e15);
    let (mut whole, f) = if int_end.is_some() {
        (v.floor(), v - v.floor())
    } else {
        (0.0, v)
    };
    let (mut num, mut den) = match fixed {
        Some(d) => ((f * d as f64).round() as u64, d),
        None => {
            let max = 10u64.pow(den_digits) - 1;
            let mut best = (f.round() as u64, 1u64);
            let mut err = (f - best.0 as f64).abs();
            for d in 2..=max {
                let n = (f * d as f64).round();
                let e = (f - n / d as f64).abs();
                if e < err - 1e-12 {
                    best = (n as u64, d);
                    err = e;
                }
            }
            best
        }
    };
    if int_end.is_some() && num >= den {
        whole += 1.0;
        num = 0;
    }
    if num == 0 && fixed.is_none() {
        den = 1;
    }

    fn width(ts: &[TextToken]) -> usize {
        ts.iter()
            .map(|t| match t {
                TextToken::Text(s) => s.chars().count(),
                _ => 1,
            })
            .sum()
    }
    // Writes `digits` right-aligned into the digit tokens of `ts`; digits
    // beyond the tokens go into the first one.
    fn fill(ts: &[TextToken], digits: &str) -> String {
        let digits: Vec<char> = digits.chars().collect();
        let count = ts.iter().filter(|t| matches!(t, TextToken::Digit(_))).count() as i64;
        let mut out = String::new();
        let mut index = 0i64;
        let start = digits.len() as i64 - count;
        for t in ts {
            match t {
                TextToken::Digit(d) => {
                    let at = start + index;
                    if index == 0 && at > 0 {
                        out.extend(&digits[..at as usize]);
                    }
                    if at >= 0 {
                        out.push(digits[at as usize]);
                    } else {
                        match d.kind {
                            '0' => out.push('0'),
                            '?' => out.push(' '),
                            _ => {}
                        }
                    }
                    index += 1;
                }
                TextToken::Literal(c) => out.push(*c),
                TextToken::Text(s) => out.push_str(s),
                TextToken::Ghost(_) | TextToken::Spacer(_) => out.push(' '),
                TextToken::Raw => {}
                _ => {}
            }
        }
        out
    }
    let render_fraction = |num: u64, den: u64| -> String {
        let mut out = fill(&tokens[num_start..num_end], &num.to_string());
        out.push_str(&fill(&tokens[num_end..den_start], ""));
        if fixed.is_some() {
            out.push_str(&fill(den_tokens, ""));
        } else {
            let den_kinds = kinds(den_tokens);
            let d = den.to_string();
            if den_kinds.contains(&'?') {
                // Left-aligned; `?` keeps the width with spaces.
                out.push_str(&d);
                for k in den_kinds.iter().skip(d.len()) {
                    match k {
                        '?' => out.push(' '),
                        '0' => out.push('0'),
                        _ => {}
                    }
                }
            } else {
                out.push_str(&fill(den_tokens, &d));
            }
        }
        out
    };

    let mut text = String::new();
    if value < 0.0 && (whole > 0.0 || num > 0) {
        text.push('-');
    }
    text.push_str(&fill(&tokens[..int_start.min(num_start)], ""));
    let Some(int_end) = int_end else {
        text.push_str(&render_fraction(num, den));
        text.push_str(&fill(&tokens[den_end..], ""));
        return Some(text);
    };
    let int_tokens = &tokens[int_start..int_end];
    let separator = &tokens[int_end..num_start];
    let last_int = *int_kinds.last().unwrap_or(&'#');
    let forced = num_kinds.contains(&'0');
    let any_question = int_kinds.contains(&'?')
        || num_kinds.contains(&'?')
        || kinds(den_tokens).contains(&'?');
    let whole_text = format!("{whole}");
    match (whole > 0.0, num > 0) {
        (true, true) => {
            text.push_str(&fill(int_tokens, &whole_text));
            text.push_str(&fill(separator, ""));
            text.push_str(&render_fraction(num, den));
        }
        (false, true) => {
            text.push_str(&fill(int_tokens, ""));
            if last_int == '0' {
                text.push_str(&fill(separator, ""));
            } else if last_int == '?' || num_kinds.first() == Some(&'?') {
                text.push_str(&" ".repeat(width(separator)));
            }
            text.push_str(&render_fraction(num, den));
        }
        (has_whole, false) => {
            let shown = if has_whole { whole_text.as_str() } else { "0" };
            if forced {
                if has_whole || last_int != '#' {
                    text.push_str(&fill(int_tokens, shown));
                    text.push_str(&fill(separator, ""));
                } else {
                    text.push_str(&fill(int_tokens, ""));
                }
                text.push_str(&render_fraction(0, if fixed.is_some() { den } else { 1 }));
            } else {
                text.push_str(&fill(int_tokens, shown));
                if any_question {
                    text.push_str(&" ".repeat(width(&tokens[int_end..den_end])));
                }
            }
        }
    }
    text.push_str(&fill(&tokens[den_end..], ""));
    Some(text)
}

fn parse_day(day_str: &str) -> Result<(u32, String), String> {
    let bytes = day_str.bytes();
    let bytes_len = bytes.len();
    if bytes_len <= 2 {
        match day_str.parse::<u32>() {
            Ok(y) => {
                if bytes_len == 2 {
                    return Ok((y, "dd".to_string()));
                } else {
                    return Ok((y, "d".to_string()));
                }
            }
            Err(_) => return Err("Not a valid day".to_string()),
        }
    }
    Err("Not a valid day".to_string())
}

fn parse_month(month_str: &str, locale: &Locale) -> Result<(u32, String), String> {
    let bytes = month_str.bytes();
    let bytes_len = bytes.len();
    if bytes_len <= 2 {
        match month_str.parse::<u32>() {
            Ok(y) => {
                if bytes_len == 2 {
                    return Ok((y, "mm".to_string()));
                } else {
                    return Ok((y, "m".to_string()));
                }
            }
            Err(_) => return Err("Not a valid month".to_string()),
        }
    }

    let month_names_short = &locale.dates.months_short;
    let month_names_long = &locale.dates.months;
    if let Some(m) = month_names_short.iter().position(|r| r == month_str) {
        return Ok((m as u32 + 1, "mmm".to_string()));
    }
    if let Some(m) = month_names_long.iter().position(|r| r == month_str) {
        return Ok((m as u32 + 1, "mmmm".to_string()));
    }
    Err("Not a valid month".to_string())
}

fn parse_year(year_str: &str) -> Result<(i32, String), String> {
    // year is either 2 digits or 4 digits
    // 23 -> 2023
    // 75 -> 1975
    // 30 is the split number (yeah, that's not going to be a problem any time soon)
    // 30 => 1930
    // 29 => 2029
    let bytes = year_str.bytes();
    let bytes_len = bytes.len();
    if bytes_len != 2 && bytes_len != 4 {
        return Err("Not a valid year".to_string());
    }
    match year_str.parse::<i32>() {
        Ok(y) => {
            if y < 30 {
                Ok((2000 + y, "yy".to_string()))
            } else if y < 100 {
                Ok((1900 + y, "yy".to_string()))
            } else {
                Ok((y, "yyyy".to_string()))
            }
        }
        Err(_) => Err("Not a valid year".to_string()),
    }
}

// Check if it is a date. Other spreadsheet engines support a wide variety of dates formats
// Here we support a small subset of them.
//
// The grammar is:
//
// date -> long_date | short_date | iso-date
// short_date -> month separator year
// long_date -> day separator month separator year
// iso_date -> long_year separator number_month separator number_day
// separator -> "/" | "-" | "."
// day -> number | padded number
// month -> number_month | name_month
// number_month -> number | padded number |
// name_month -> short name | full name
// year -> short_year | long year
//
// NOTE 1: The separator has to be the same
// NOTE 2: In some engines "2/3" is implemented ad "2/March of the present year"
// NOTE 3: I did not implement the "short date"
pub(crate) fn parse_date(value: &str, locale: &Locale) -> Result<(i32, String), String> {
    let separator = if value.contains('/') {
        '/'
    } else if value.contains('-') {
        '-'
    } else if value.contains('.') {
        '.'
    } else {
        return Err("Not a valid date".to_string());
    };

    let parts: Vec<&str> = value.split(separator).collect();
    let mut is_iso_date = false;
    let mut day_first = true;
    let (day_str, month_str, year_str) = if parts.len() == 3 {
        if parts[0].len() == 4 {
            // ISO date  yyyy-mm-dd
            if !parts[1].chars().all(char::is_numeric) {
                return Err("Not a valid date".to_string());
            }
            if !parts[2].chars().all(char::is_numeric) {
                return Err("Not a valid date".to_string());
            }
            is_iso_date = true;
            (parts[2], parts[1], parts[0])
        } else {
            //  localized date dd-mm-yyyy or mm-dd-yyyy
            // CellX: a month name fixes the order whatever the locale, so
            // "2-Feb-2026" is the 2nd of February and "Feb-2-2026" too.
            let is_name = |s: &str| !s.is_empty() && s.chars().all(char::is_alphabetic);
            if is_name(parts[1]) {
                (parts[0], parts[1], parts[2])
            } else if is_name(parts[0]) {
                day_first = false;
                (parts[1], parts[0], parts[2])
            } else if locale.dates.date_formats.short.starts_with('d') {
                (parts[0], parts[1], parts[2])
            } else {
                day_first = false;
                (parts[1], parts[0], parts[2])
            }
        }
    } else {
        return Err("Not a valid date".to_string());
    };
    let (day, day_format) = parse_day(day_str)?;
    let (month, month_format) = parse_month(month_str, locale)?;
    let (year, year_format) = parse_year(year_str)?;
    let serial_number = match date_to_serial_number(day, month, year) {
        Ok(n) => n,
        Err(_) => return Err("Not a valid date".to_string()),
    };
    if is_iso_date {
        Ok((
            serial_number,
            format!("yyyy{separator}{month_format}{separator}{day_format}"),
        ))
    } else if !day_first {
        Ok((
            serial_number,
            format!("{month_format}{separator}{day_format}{separator}{year_format}"),
        ))
    } else {
        Ok((
            serial_number,
            format!("{day_format}{separator}{month_format}{separator}{year_format}"),
        ))
    }
}

/// Parses a formatted number, returning the numeric value together with the format
/// Uses heuristics to guess the format string
/// "$ 123,345.678" => (123345.678, "$#,##0.00")
/// "30.34%" => (0.3034, "0.00%")
/// 100€ => (100, "100€")
/// A time of day typed into a cell, with the format Excel gives it.
fn parse_time_input(text: &str) -> Option<(f64, String)> {
    let lower = text.to_ascii_lowercase();
    let am_pm = lower.ends_with("am") || lower.ends_with("pm");
    if !text.contains(':') && !am_pm {
        return None;
    }
    let fraction = crate::functions::date_and_time::parse_time_of_day(text)?;
    let seconds = text.matches(':').count() >= 2;
    let format = match (seconds, am_pm) {
        (false, false) => "h:mm",
        (true, false) => "h:mm:ss",
        (false, true) => "h:mm AM/PM",
        (true, true) => "h:mm:ss AM/PM",
    };
    Some((fraction, format.to_string()))
}

/// A time, or a date followed by a time, typed into a cell.
fn parse_date_time_input(text: &str, locale: &Locale) -> Option<(f64, String)> {
    if let Some(time) = parse_time_input(text) {
        return Some(time);
    }
    let (date, time) = text.split_once(char::is_whitespace)?;
    let (serial, date_format) = parse_date(date, locale).ok()?;
    let (fraction, time_format) = parse_time_input(time.trim())?;
    Some((serial as f64 + fraction, format!("{date_format} {time_format}")))
}

pub(crate) fn parse_formatted_number(
    original: &str,
    currencies: &[&str],
    locale: &Locale,
) -> Result<(f64, Option<String>), String> {
    let value = original.trim();
    let scientific_format = "0.00E+00";

    let symbols = &locale.numbers.symbols;
    let decimal_separator = symbols.decimal.chars().next().unwrap_or('.');
    let group_separator = symbols.group.chars().next().unwrap_or(',');

    // Check if it is a percentage
    if let Some(p) = value.strip_suffix('%') {
        let (f, options) = parse_number(p.trim(), decimal_separator, group_separator)?;
        if options.is_scientific {
            return Ok((f / 100.0, Some(scientific_format.to_string())));
        }
        // We ignore the separator
        if options.decimal_digits > 0 {
            // Percentage format with decimals
            return Ok((f / 100.0, Some("#,##0.00%".to_string())));
        }
        // Percentage format standard
        return Ok((f / 100.0, Some("#,##0%".to_string())));
    }

    // check if it is a currency in currencies
    for currency in currencies {
        if let Some(p) = value.strip_prefix(&format!("-{currency}")) {
            let (f, options) = parse_number(p.trim(), decimal_separator, group_separator)?;
            if options.is_scientific {
                return Ok((f, Some(scientific_format.to_string())));
            }
            if options.decimal_digits > 0 {
                return Ok((-f, Some(format!("{currency}#,##0.00"))));
            }
            return Ok((-f, Some(format!("{currency}#,##0"))));
        } else if let Some(p) = value.strip_prefix(currency) {
            let (f, options) = parse_number(p.trim(), decimal_separator, group_separator)?;
            if options.is_scientific {
                return Ok((f, Some(scientific_format.to_string())));
            }
            if options.decimal_digits > 0 {
                return Ok((f, Some(format!("{currency}#,##0.00"))));
            }
            return Ok((f, Some(format!("{currency}#,##0"))));
        } else if let Some(p) = value.strip_suffix(currency) {
            let (f, options) = parse_number(p.trim(), decimal_separator, group_separator)?;
            if options.is_scientific {
                return Ok((f, Some(scientific_format.to_string())));
            }
            if options.decimal_digits > 0 {
                let currency_format = &format!("#,##0.00{currency}");
                return Ok((f, Some(currency_format.to_string())));
            }
            let currency_format = &format!("#,##0{currency}");
            return Ok((f, Some(currency_format.to_string())));
        }
    }

    // A time ("13:30", "1:30 PM") or a date and time ("2025-05-04 13:30"),
    // as Excel reads them on entry.
    if let Some((serial, format)) = parse_date_time_input(value, locale) {
        return Ok((serial, Some(format)));
    }

    // check if it is a date. NOTE: we don't trim the original here
    if let Ok((serial_number, format)) = parse_date(original, locale) {
        return Ok((serial_number as f64, Some(format)));
    }

    // Lastly we check if it is a number
    let (f, options) = parse_number(value, decimal_separator, group_separator)?;
    if options.is_scientific {
        return Ok((f, Some(scientific_format.to_string())));
    }
    if options.has_commas {
        if options.decimal_digits > 0 {
            // group separator and two decimal points
            return Ok((f, Some("#,##0.00".to_string())));
        }
        // Group separator and no decimal points
        return Ok((f, Some("#,##0".to_string())));
    }
    Ok((f, None))
}

struct NumberOptions {
    has_commas: bool,
    is_scientific: bool,
    decimal_digits: usize,
}

// tries to parse 'value' as a number.
// If it is a number it either uses commas as thousands separator or it does not
fn parse_number(
    value: &str,
    decimal_separator: char,
    group_separator: char,
) -> Result<(f64, NumberOptions), String> {
    let mut position = 0;
    let characters: Vec<char> = value.chars().collect();
    let len = characters.len();
    if len == 0 {
        return Err("Cannot parse number".to_string());
    }
    let mut chars = String::from("");
    let mut group_separator_index = Vec::new();
    // get the sign
    let sign = if characters[0] == '-' {
        position += 1;
        -1.0
    } else if characters[0] == '+' {
        position += 1;
        1.0
    } else {
        1.0
    };

    if position >= len {
        return Err("Cannot parse number".to_string());
    }

    if characters[position] == group_separator {
        return Err("Cannot parse number".to_string());
    }

    // numbers before the decimal point
    while position < len {
        let x = characters[position];
        if x.is_ascii_digit() {
            chars.push(x);
        } else if x == group_separator {
            group_separator_index.push(chars.len());
        } else {
            break;
        }
        position += 1;
    }
    // Check the group separator is in multiples of three
    for index in &group_separator_index {
        if (chars.len() - index) % 3 != 0 {
            return Err("Cannot parse number".to_string());
        }
    }
    let mut decimal_digits = 0;
    if position < len && characters[position] == decimal_separator {
        // numbers after the decimal point
        chars.push('.');
        position += 1;
        let start_position = 0;
        while position < len {
            let x = characters[position];
            if x.is_ascii_digit() {
                chars.push(x);
            } else {
                break;
            }
            position += 1;
        }
        decimal_digits = position - start_position;
    }
    let mut is_scientific = false;
    if position + 1 < len && (characters[position] == 'e' || characters[position] == 'E') {
        // exponential side
        is_scientific = true;
        let x = characters[position + 1];
        if x == '-' || x == '+' || x.is_ascii_digit() {
            chars.push('e');
            chars.push(x);
            position += 2;
            while position < len {
                let x = characters[position];
                if x.is_ascii_digit() {
                    chars.push(x);
                } else {
                    break;
                }
                position += 1;
            }
        }
    }
    if position != len {
        return Err("Could not parse number".to_string());
    };
    match parse_finite_number(&chars) {
        None => Err("Failed to parse to double".to_string()),
        Some(v) => Ok((
            sign * v,
            NumberOptions {
                has_commas: !group_separator_index.is_empty(),
                is_scientific,
                decimal_digits,
            },
        )),
    }
}
