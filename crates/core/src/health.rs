//! The result of one check of the `doctor` tool: what a backend or a safeguard found out about
//! itself without sending any input.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    /// Works.
    Ok,
    /// Works, but something may not do what the person expects.
    Warn,
    /// Does not work, or refuses everything.
    Fail,
    /// Not set up in this profile, so there is nothing to check.
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub status: Health,
    pub detail: String,
}

impl Check {
    fn new(status: Health, name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status,
            detail: detail.into(),
        }
    }

    pub fn ok(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(Health::Ok, name, detail)
    }

    pub fn warn(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(Health::Warn, name, detail)
    }

    pub fn fail(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(Health::Fail, name, detail)
    }

    pub fn off(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(Health::Off, name, detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_serialises_with_a_lower_case_status() {
        let json = serde_json::to_value(Check::warn("input", "careful")).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"name": "input", "status": "warn", "detail": "careful"})
        );
        for (check, status) in [
            (Check::ok("a", ""), Health::Ok),
            (Check::fail("a", ""), Health::Fail),
            (Check::off("a", ""), Health::Off),
        ] {
            assert_eq!(check.status, status);
        }
    }
}
