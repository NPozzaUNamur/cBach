//! A running reduction over the values of one group. The state is a fixed set
//! of numbers whatever the sample rate, so a window of ten minutes at one
//! sample per second costs the same as a window of one second. No sample buffer
//! is ever kept.
//!
//! A value that cannot serve the operation, for instance a word where a number
//! is needed, is dropped and counted. It is never fatal. The sample is already
//! consumed from the blackboard, so failing the job would not save it, and it
//! would destroy the good readings next to it.

use crate::model::operation::Operation;

/// A running reduction over the values of one group.
#[derive(Debug, Clone)]
pub struct Accumulator {
    operation: Operation,
    /// Values folded in, including non-numeric ones for `count`/`last`.
    accepted: u64,
    sum: f64,
    min: f64,
    max: f64,
    last: Option<Box<str>>,
}

impl Accumulator {
    /// An empty accumulator for `operation`.
    pub fn new(operation: Operation) -> Self {
        Self {
            operation,
            accepted: 0,
            sum: 0.0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
            last: None,
        }
    }

    /// Fold `value` in.
    ///
    /// # Returns
    ///
    /// `false` if the value was unusable for this operation, in which case
    /// nothing was folded and the caller should count it as dropped.
    pub fn accept(&mut self, value: &str) -> bool {
        if self.operation.is_numeric() {
            // `"inf"` and `"NaN"` parse in Rust, and either would poison every
            // later value in the window.
            match value.parse::<f64>() {
                Ok(number) if number.is_finite() => {
                    self.sum += number;
                    self.min = self.min.min(number);
                    self.max = self.max.max(number);
                }
                _ => return false,
            }
        }
        self.accepted += 1;
        self.last = Some(value.into());
        true
    }

    /// The reduced value.
    ///
    /// # Returns
    ///
    /// `None` if nothing was accepted. An empty window emits nothing instead of
    /// a zero, which could not be distinguished from a real zero.
    pub fn value(&self) -> Option<Box<str>> {
        if self.accepted == 0 {
            return None;
        }
        Some(match self.operation {
            Operation::Mean => render(self.sum / self.accepted as f64),
            Operation::Sum => render(self.sum),
            Operation::Count => self.accepted.to_string().into_boxed_str(),
            Operation::Min => render(self.min),
            Operation::Max => render(self.max),
            Operation::Last => self.last.clone()?,
        })
    }

    /// How many values have been folded in.
    pub fn accepted(&self) -> u64 {
        self.accepted
    }
}

/// Decimal places an aggregate is rendered to.
///
/// A mean of heart rates is not meaningful to fourteen decimal places, and the
/// full `f64` rendering (`64.36363636363636`) is hard to read in a log, on a
/// handset or in a figure. Three places keep a `sum` of small quantities exact
/// and still make a `mean` readable.
const PLACES: usize = 3;

// Render a number as an atom, with no fraction when it has none and no useless
// precision when it has one.
//
// The result cannot be parsed back as a bare atom when it contains a `.` or a
// `-`, because the bareword charset is alphanumeric plus `_`. A consumer that
// matches on a literal must quote it, as in `ask(mean(bed7,"71.5"))`. This
// still matches, because a quoted atom and a bare atom both give the same
// `Leaf::Atom`.
fn render(number: f64) -> Box<str> {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        return format!("{}", number as i64).into_boxed_str();
    }
    // Trim the zeros `{:.3}` pads with, so 70.5 stays `70.5` rather than `70.500`.
    let rendered = format!("{number:.PLACES$}");
    let trimmed = rendered.trim_end_matches('0').trim_end_matches('.');
    trimmed.to_string().into_boxed_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fold(operation: Operation, values: &[&str]) -> Option<Box<str>> {
        let mut running = Accumulator::new(operation);
        for value in values {
            running.accept(value);
        }
        running.value()
    }

    #[test]
    fn accumulator_should_average_the_accepted_values() {
        assert_eq!(fold(Operation::Mean, &["70", "72", "74"]).as_deref(), Some("72"));
        assert_eq!(fold(Operation::Mean, &["70", "71"]).as_deref(), Some("70.5"));
    }

    #[test]
    fn accumulator_should_sum_the_accepted_values() {
        assert_eq!(fold(Operation::Sum, &["1", "2", "3.5"]).as_deref(), Some("6.5"));
    }

    #[test]
    fn accumulator_should_count_every_value_including_a_non_numeric_one() {
        assert_eq!(fold(Operation::Count, &["70", "absent", "72"]).as_deref(), Some("3"));
    }

    #[test]
    fn accumulator_should_keep_the_smallest_and_largest_numerically() {
        // Lexicographically "9" > "10"; numerically it is not.
        assert_eq!(fold(Operation::Min, &["9", "10"]).as_deref(), Some("9"));
        assert_eq!(fold(Operation::Max, &["9", "10"]).as_deref(), Some("10"));
    }

    #[test]
    fn accumulator_should_keep_the_last_value_verbatim() {
        assert_eq!(fold(Operation::Last, &["70", "sleeping"]).as_deref(), Some("sleeping"));
    }

    #[test]
    fn accumulator_should_not_accept_a_non_numeric_value_for_a_numeric_operation() {
        let mut running = Accumulator::new(Operation::Mean);
        assert!(running.accept("70"));
        assert!(!running.accept("sleeping"), "a word cannot join a mean");
        assert_eq!(running.accepted(), 1);
        assert_eq!(running.value().as_deref(), Some("70"));
    }

    #[test]
    fn accumulator_should_not_accept_an_infinite_or_undefined_value() {
        let mut running = Accumulator::new(Operation::Sum);
        assert!(!running.accept("inf"), "one infinity would poison the window");
        assert!(!running.accept("NaN"));
        assert!(running.accept("1"));
        assert_eq!(running.value().as_deref(), Some("1"));
    }

    #[test]
    fn accumulator_should_report_no_value_for_an_empty_window() {
        assert_eq!(fold(Operation::Mean, &[]), None);
        assert_eq!(fold(Operation::Count, &[]), None, "an empty window is silent, not zero");
    }

    #[test]
    fn accumulator_should_report_no_value_when_every_sample_was_unusable() {
        assert_eq!(fold(Operation::Mean, &["sleeping", "absent"]), None);
    }

    #[test]
    fn accumulator_should_stay_constant_size_across_many_values() {
        // The state does not grow with the number of samples.
        let mut running = Accumulator::new(Operation::Mean);
        for value in 0..10_000 {
            running.accept(&value.to_string());
        }
        assert_eq!(running.accepted(), 10_000);
        assert_eq!(std::mem::size_of_val(&running), std::mem::size_of::<Accumulator>());
    }

    #[test]
    fn render_should_not_print_a_fraction_for_a_whole_number() {
        assert_eq!(&*render(72.0), "72");
        assert_eq!(&*render(-3.0), "-3");
        assert_eq!(&*render(71.5), "71.5");
    }

    #[test]
    fn render_should_not_print_spurious_precision() {
        // 708 / 11, the value a mean of eleven readings produces.
        assert_eq!(&*render(708.0 / 11.0), "64.364");
    }

    #[test]
    fn render_should_not_pad_a_short_fraction_with_zeros() {
        assert_eq!(&*render(70.5), "70.5");
        assert_eq!(&*render(70.25), "70.25");
    }

    #[test]
    fn accumulator_should_round_a_mean_to_a_readable_value() {
        // Tests the whole path, not only the formatter.
        assert_eq!(fold(Operation::Mean, &["70", "71", "72", "64"]).as_deref(), Some("69.25"));
    }
}
