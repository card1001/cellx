use std::cmp::Ordering;

use crate::{calc_result::CalcResult, expressions::types::CellReferenceIndex, model::Model};

use super::util::compare_values;

// NOTE: We don't know how Excel exactly implements binary search internally.
// This means that if the values on the lookup range are not in order our results and Excel's will differ

// Assumes values are in ascending order, returns matching index or the largest value smaller than target.
// Returns None if target is smaller than the smaller value.
pub(crate) fn binary_search_or_smaller<T: Ord>(target: &T, array: &[T]) -> Option<i32> {
    // We apply binary search leftmost for value in the range
    let n = array.len();
    let mut l = 0;
    let mut r = n;
    while l < r {
        let m = (l + r) / 2;
        if &array[m] < target {
            l = m + 1;
        } else {
            r = m;
        }
    }
    if l == n {
        return Some((l - 1) as i32);
    }
    // Now l points to the leftmost element
    if &array[l] == target {
        return Some(l as i32);
    }
    // If target is less than the minimum return None
    if l == 0 {
        return None;
    }
    Some((l - 1) as i32)
}

// Assumes values are in ascending order, returns matching index or the smaller value larger than target.
// Returns None if target is smaller than the smaller value.
pub(crate) fn binary_search_or_greater<T: Ord>(target: &T, array: &[T]) -> Option<i32> {
    let mut l = 0;
    let mut r = array.len();
    while l < r {
        let mut m = (l + r) / 2;
        match &array[m].cmp(target) {
            Ordering::Less => {
                l = m + 1;
            }
            Ordering::Greater => {
                r = m;
            }
            Ordering::Equal => {
                while m > 1 {
                    if &array[m - 1] == target {
                        m -= 1;
                    } else {
                        break;
                    }
                }
                return Some(m as i32);
            }
        }
    }
    // If target is larger than the maximum return None
    if r == array.len() {
        return None;
    }
    // Now r points to the rightmost element
    Some(r as i32)
}

// Assumes values are in descending order
pub(crate) fn binary_search_descending_or_smaller<T: Ord>(target: &T, array: &[T]) -> Option<i32> {
    let n = array.len();
    let mut l = 0;
    let mut r = n;
    while l < r {
        let m = (l + r) / 2;
        let mut index = n - m - 1;
        match &array[index].cmp(target) {
            Ordering::Less => {
                l = m + 1;
            }
            Ordering::Greater => {
                r = m;
            }
            Ordering::Equal => {
                while index < n - 1 {
                    if &array[index + 1] == target {
                        index += 1;
                    } else {
                        break;
                    }
                }
                return Some(index as i32);
            }
        }
    }
    if l == 0 {
        return None;
    }
    Some((n - l) as i32)
}

// Assumes values are in descending order, returns matching index or the smaller value larger than target.
// Returns None if target is smaller than the smaller value.
pub(crate) fn binary_search_descending_or_greater<T: Ord>(target: &T, array: &[T]) -> Option<i32> {
    let n = array.len();
    let mut l = 0;
    let mut r = n;
    while l < r {
        let m = (l + r) / 2;
        let mut index = n - m - 1;
        match &array[index].cmp(target) {
            Ordering::Less => {
                l = m + 1;
            }
            Ordering::Greater => {
                r = m;
            }
            Ordering::Equal => {
                while index < n - 1 {
                    if &array[index + 1] == target {
                        index += 1;
                    } else {
                        break;
                    }
                }
                return Some(index as i32);
            }
        }
    }
    if r == n {
        return None;
    }
    Some((n - r - 1) as i32)
}

impl<'a> Model<'a> {
    /// Returns an array with the list of cell values in the range
    pub(crate) fn prepare_array(
        &mut self,
        left: &CellReferenceIndex,
        right: &CellReferenceIndex,
        is_row_vector: bool,
    ) -> Vec<CalcResult> {
        let n = if is_row_vector {
            right.row - left.row
        } else {
            right.column - left.column
        } + 1;
        let mut result = vec![];
        for index in 0..n {
            let row;
            let column;
            if is_row_vector {
                row = left.row + index;
                column = left.column;
            } else {
                column = left.column + index;
                row = left.row;
            }
            let value = self.evaluate_cell(CellReferenceIndex {
                sheet: left.sheet,
                row,
                column,
            });
            result.push(value);
        }
        result
    }
}

/// Old style binary search over an already materialized vector of values.
/// Returns the index of the matching element or the largest element smaller
/// than `target`. Returns `-2` if `target` is smaller than every element.
pub(crate) fn binary_search_on_array(target: &CalcResult, array: &[CalcResult]) -> i32 {
    // CellX: Excel's own midpoints, on inclusive bounds. The answer is the
    // same on sorted data, but on unsorted data (which LOOKUP and approximate
    // VLOOKUP do not check) it decides which value is found:
    // LOOKUP("DOUBLE",{"DOUBLE","BLANK","STRING","REF","AREA"}) finds the
    // first one in Excel (Apache POI FormulaEvalTestData).
    //
    // CellX: empty cells are skipped, as in Excel: a midpoint on an empty cell
    // is moved to the nearest value below it (or above it, if there is none),
    // and the answer is never an empty cell. `LOOKUP(x,D8:D1000,F8:F1000)`
    // with 60 dates and then empty rows found an empty row (Enron e280, e112).
    let empty = |i: i64| matches!(array[i as usize], CalcResult::EmptyCell);
    let mut low: i64 = 0;
    let mut high: i64 = array.len() as i64 - 1;
    while low <= high {
        let mut middle = (low + high) / 2;
        let block_end = middle;
        if empty(middle) && !matches!(target, CalcResult::EmptyCell) {
            while middle >= low && empty(middle) {
                middle -= 1;
            }
            if middle < low {
                // Nothing but empty cells from `low` to the midpoint.
                low = block_end + 1;
                continue;
            }
        }
        match compare_values(&array[middle as usize], target) {
            -1 => low = block_end + 1,
            1 => high = middle - 1,
            _ => {
                // Excel answers with the last of equal neighbours
                // (MATCH("delta",{"Alpha","Beta","Delta","Delta","Gamma"}) is 4).
                let mut index = middle as usize;
                while index + 1 < array.len() && !empty(index as i64 + 1) && compare_values(&array[index + 1], target) == 0 {
                    index += 1;
                }
                return index as i32;
            }
        }
    }
    // high is the largest element smaller than target; -1 if there is none.
    while high >= 0 && empty(high) && !matches!(target, CalcResult::EmptyCell) {
        high -= 1;
    }
    if high < 0 {
        return -2;
    }
    high as i32
}
