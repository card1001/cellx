// [$$-en-US]#,##0.00_);[Red]([$$-en-US]#,##0.00)

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use crate::formatter::lexer::{Lexer, Token};

#[test]
fn dollar_en_us() {
    let mut lexer = Lexer::new("[$$-en-US]");
    let token = lexer.next_token();
    assert!(matches!(token, Token::Currency('$')));
}

#[test]
fn dollar_409() {
    let mut lexer = Lexer::new("[$$-409]");
    let token = lexer.next_token();
    assert!(matches!(token, Token::Currency('$')));
}

#[test]
fn locale_without_symbol() {
    // CellX: Enron e237 `[$-409]#,##0.00_);[RED]\(#,##0.00\)` was #VALUE!.
    let locale = crate::locale::get_locale("en").unwrap();
    let f = "[$-409]#,##0.00_);[RED]\\(#,##0.00\\)";
    assert_eq!(crate::formatter::format::format_number(1234.5, f, locale).text, "1,234.50 ");
    assert_eq!(crate::formatter::format::format_number(-2.0, f, locale).text, "(2.00)");
    let date = crate::formatter::format::format_number(36831.0, "[$-409]d-mmm-yy", locale);
    assert_eq!(date.text, "1-Nov-00");
    let usd = crate::formatter::format::format_number(3.0, "[$USD-409] 0", locale);
    assert_eq!(usd.text, "USD 3");
}
