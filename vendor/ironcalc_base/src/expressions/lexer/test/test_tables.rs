#![allow(clippy::unwrap_used)]

use crate::expressions::{
    lexer::{Lexer, LexerMode},
    token::{TableReference, TableSpecifier, TokenType::*},
};
use crate::language::get_language;
use crate::locale::get_locale;

fn new_lexer(formula: &str) -> Lexer<'_> {
    let locale = get_locale("en").unwrap();
    let language = get_language("en").unwrap();
    Lexer::new(formula, LexerMode::A1, locale, language)
}

#[test]
fn table_this_row() {
    let mut lx = new_lexer("tbInfo[[#This Row], [Jan]:[Dec]]");
    assert_eq!(
        lx.next_token(),
        StructuredReference {
            table_name: "tbInfo".to_string(),
            specifier: Some(TableSpecifier::ThisRow),
            table_reference: Some(TableReference::RangeReference((
                "Jan".to_string(),
                "Dec".to_string()
            )))
        }
    );
    assert_eq!(lx.next_token(), EOF);
}

#[test]
fn table_no_specifier() {
    let mut lx = new_lexer("tbInfo[December]");
    assert_eq!(
        lx.next_token(),
        StructuredReference {
            table_name: "tbInfo".to_string(),
            specifier: None,
            table_reference: Some(TableReference::ColumnReference("December".to_string()))
        }
    );
    assert_eq!(lx.next_token(), EOF);
}

#[test]
fn table_no_specifier_white_spaces() {
    let mut lx = new_lexer("tbInfo[[First Month]]");
    assert_eq!(
        lx.next_token(),
        StructuredReference {
            table_name: "tbInfo".to_string(),
            specifier: None,
            table_reference: Some(TableReference::ColumnReference("First Month".to_string()))
        }
    );
    assert_eq!(lx.next_token(), EOF);
}

#[test]
fn table_totals_no_reference() {
    let mut lx = new_lexer("tbInfo[#Totals]");
    assert_eq!(
        lx.next_token(),
        StructuredReference {
            table_name: "tbInfo".to_string(),
            specifier: Some(TableSpecifier::Totals),
            table_reference: None
        }
    );
    assert_eq!(lx.next_token(), EOF);
}

#[test]
fn cellx_two_specifiers_with_and_without_columns() {
    let cases = [
        ("T[[#Headers],[#Data],[Amount]]", TableSpecifier::HeadersData, Some(TableReference::ColumnReference("Amount".to_string()))),
        ("T[[#Data], [#Totals], [A]:[B]]", TableSpecifier::DataTotals, Some(TableReference::RangeReference(("A".to_string(), "B".to_string())))),
        ("T[[#Headers],[#Data]]", TableSpecifier::HeadersData, None),
        ("T[[#Data],[#Totals]]", TableSpecifier::DataTotals, None),
        ("T[[#Totals]]", TableSpecifier::Totals, None),
    ];
    for (formula, specifier, reference) in cases {
        let mut lx = new_lexer(formula);
        assert_eq!(
            lx.next_token(),
            StructuredReference { table_name: "T".to_string(), specifier: Some(specifier), table_reference: reference },
            "{formula}"
        );
        assert_eq!(lx.next_token(), EOF, "{formula}");
    }
    // Excel only combines neighbouring parts.
    let mut lx = new_lexer("T[[#Headers],[#Totals]]");
    assert!(!matches!(lx.next_token(), StructuredReference { .. }));
}
