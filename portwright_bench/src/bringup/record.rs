//! Taking down what a test reads: a value with or without a limit, and its verdict. The bring-up checks and the
//! production test share it.

use super::report::{Bound, Limit, Reading, Value, Verdict};

/// Something that keeps the values of the test that runs.
pub(crate) trait Record {
    /// Keeps `value`, and tells whoever watches.
    fn take(&mut self, value: Value);

    /// Takes a reading down with its limit. Whether it holds; without a limit it does.
    fn put(&mut self, name: &str, reading: Reading, limit: Option<Limit>) -> bool {
        let value = Value::new(name, reading, limit);
        let good = value.verdict != Verdict::Fail;
        self.take(value);
        good
    }

    /// A number without a limit.
    fn measured(&mut self, name: &str, value: f64, unit: &str) {
        self.put(name, number(value, unit), None);
    }

    /// A text without an expectation.
    fn noted(&mut self, name: &str, value: impl Into<String>)
    where
        Self: Sized,
    {
        let value = value.into();
        self.put(name, Reading::Text { value }, None);
    }

    /// A number that must be from `min` to `max`, as `source` says. Whether it is.
    fn within(
        &mut self,
        name: &str,
        value: f64,
        unit: &str,
        (min, max): (Option<f64>, Option<f64>),
        source: &str,
    ) -> bool {
        let limit = Limit {
            bound: Bound::Range { min, max },
            source: source.to_owned(),
        };
        self.put(name, number(value, unit), Some(limit))
    }

    /// A text that must be `expected`, as `source` says. Whether it is.
    fn expect(
        &mut self,
        name: &str,
        value: impl Into<String>,
        expected: &str,
        source: &str,
    ) -> bool
    where
        Self: Sized,
    {
        let limit = Limit {
            bound: Bound::Expected {
                expected: expected.to_owned(),
            },
            source: source.to_owned(),
        };
        let value = value.into();
        self.put(name, Reading::Text { value }, Some(limit))
    }
}

/// `value` to six decimals: what is behind them is noise of the arithmetic.
fn number(value: f64, unit: &str) -> Reading {
    Reading::Number {
        value: (value * 1e6).round() / 1e6,
        unit: unit.to_owned(),
    }
}
