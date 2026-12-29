//! Wrapper for secret values that never renders them in formatting.

use std::fmt;

/// Wraps a secret value so `Debug` and `Display` always print `[REDACTED]`.
///
/// `Redacted<T>` intentionally does not implement `serde::Serialize`. Reading
/// the value requires an explicit call to [`Redacted::expose_secret`], which
/// makes secret use easy to audit.
///
/// ```
/// use ghost_link_core::Redacted;
///
/// let token = Redacted::new("not-a-real-secret-value");
/// assert_eq!(format!("{token}"), "[REDACTED]");
/// assert_eq!(format!("{token:?}"), "[REDACTED]");
/// assert_eq!(*token.expose_secret(), "not-a-real-secret-value");
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Redacted<T>(T);

impl<T> Redacted<T> {
    /// Wraps `value` so formatting cannot reveal it.
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// Returns the wrapped secret.
    ///
    /// Callers must not log, persist, or include the returned value in error
    /// messages.
    pub const fn expose_secret(&self) -> &T {
        &self.0
    }
}

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[cfg(test)]
mod tests {
    use super::Redacted;

    const FAKE_SECRET: &str = "not-a-real-secret-value";

    #[test]
    fn debug_and_display_do_not_leak_the_inner_value() {
        let secret = Redacted::new(FAKE_SECRET);

        let debug = format!("{secret:?}");
        let display = format!("{secret}");

        assert_eq!(debug, "[REDACTED]");
        assert_eq!(display, "[REDACTED]");
        assert!(!debug.contains(FAKE_SECRET));
        assert!(!display.contains(FAKE_SECRET));
    }

    #[test]
    fn nested_debug_formatting_does_not_leak_the_inner_value() {
        #[derive(Debug)]
        struct Holder {
            secret: Redacted<&'static str>,
        }

        let holder = Holder {
            secret: Redacted::new(FAKE_SECRET),
        };
        let rendered = format!("{holder:?}");

        assert!(rendered.contains("[REDACTED]"));
        assert!(!rendered.contains(FAKE_SECRET));
        assert_eq!(holder.secret.expose_secret(), &FAKE_SECRET);
    }

    #[test]
    fn expose_secret_returns_the_wrapped_value() {
        let secret = Redacted::new(FAKE_SECRET);
        assert_eq!(secret.expose_secret(), &FAKE_SECRET);
    }
}
