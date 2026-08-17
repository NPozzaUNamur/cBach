use std::fmt;

/// A time value: a relative duration in milliseconds or a variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimeSpec {
    Duration(u64),
    Var(Box<str>),
}

impl TimeSpec {

    pub fn millis(millis: u64) -> Self {
        TimeSpec::Duration(millis)
    }

    pub fn var(name: impl Into<Box<str>>) -> Self {
        TimeSpec::Var(name.into())
    }
}

impl fmt::Display for TimeSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TimeSpec::Duration(ms) => write!(f, "{ms}ms"),
            TimeSpec::Var(name) => write!(f, "?{name}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_should_render_in_milliseconds() {
        assert_eq!(TimeSpec::millis(5_000).to_string(), "5000ms");
    }

    #[test]
    fn var_should_render_with_a_question_mark() {
        assert_eq!(TimeSpec::var("t").to_string(), "?t");
    }

    #[test]
    fn time_specs_should_compare_by_value() {
        assert_eq!(TimeSpec::millis(200), TimeSpec::millis(200));
        assert_ne!(TimeSpec::millis(200), TimeSpec::millis(300));
        assert_ne!(TimeSpec::millis(200), TimeSpec::var("t"));
    }
}
