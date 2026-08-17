//! How the values of a window are reduced to one.
//!
//! `Min` and `Max` are numeric, not lexicographic. A lexicographic comparison
//! would answer `9` for the maximum of `9` and `10`, and this error is easy to
//! miss. A lexicographic pair can be added later under other names if a use
//! case needs one.

use std::fmt;

/// The reduction applied to a window's values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// The arithmetic mean of the numeric values.
    Mean,
    /// The sum of the numeric values.
    Sum,
    /// How many values were seen, numeric or not.
    Count,
    /// The smallest numeric value.
    Min,
    /// The largest numeric value.
    Max,
    /// The most recently seen value, verbatim.
    Last,
}

/// Every operation a directive may name, for error messages.
pub const SUPPORTED: [Operation; 6] = [
    Operation::Mean,
    Operation::Sum,
    Operation::Count,
    Operation::Min,
    Operation::Max,
    Operation::Last,
];

impl Operation {
    /// Parse the atom a directive carries.
    ///
    /// # Returns
    ///
    /// `None` if `name` is not a supported operation.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "mean" => Some(Operation::Mean),
            "sum" => Some(Operation::Sum),
            "count" => Some(Operation::Count),
            "min" => Some(Operation::Min),
            "max" => Some(Operation::Max),
            "last" => Some(Operation::Last),
            _ => None,
        }
    }

    /// The atom denoting this operation.
    pub fn keyword(&self) -> &'static str {
        match self {
            Operation::Mean => "mean",
            Operation::Sum => "sum",
            Operation::Count => "count",
            Operation::Min => "min",
            Operation::Max => "max",
            Operation::Last => "last",
        }
    }

    /// Whether this operation requires its values to be numbers.
    ///
    /// `Count` and `Last` do not, so they work over any tuple field.
    pub fn is_numeric(&self) -> bool {
        !matches!(self, Operation::Count | Operation::Last)
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.keyword())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_should_accept_every_supported_operation() {
        for operation in SUPPORTED {
            assert_eq!(Operation::parse(operation.keyword()), Some(operation));
        }
    }

    #[test]
    fn parse_should_reject_an_unknown_operation() {
        assert_eq!(Operation::parse("median"), None);
        assert_eq!(Operation::parse(""), None);
        assert_eq!(Operation::parse("MEAN"), None);
    }

    #[test]
    fn is_numeric_should_exclude_count_and_last() {
        assert!(Operation::Mean.is_numeric());
        assert!(Operation::Sum.is_numeric());
        assert!(Operation::Min.is_numeric());
        assert!(Operation::Max.is_numeric());
        assert!(!Operation::Count.is_numeric());
        assert!(!Operation::Last.is_numeric());
    }

    #[test]
    fn keyword_should_round_trip_through_parse() {
        for operation in SUPPORTED {
            assert_eq!(Operation::parse(&operation.to_string()), Some(operation));
        }
    }
}
