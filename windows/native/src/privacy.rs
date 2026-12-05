use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)[a-z0-9._%+\-]+\s*@\s*[a-z0-9-]+(?:\s*\.\s*[a-z0-9-]+)*\s*\.\s*[a-z]{2,}"
).unwrap());
static MOBILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?:^|[^0-9])(?:\+86[ -]*)?1[3-9][0-9](?:[ -]?[0-9]){8}(?:$|[^0-9])"
).unwrap());

pub fn should_mask(text: &str, settings: &Value) -> bool {
    let automatic = |key: &str| {
        let mode = &settings["Modes"][key];
        mode.is_null() || mode.as_u64() == Some(0) || mode.as_str() == Some("Automatic")
    };
    (automatic("Email") && EMAIL.is_match(text)) || (automatic("Mobile") && MOBILE.is_match(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn masks_email_and_mobile_using_existing_automatic_modes() {
        let defaults = json!({});
        assert!(should_mask("联系 demo @ example . com", &defaults));
        assert!(should_mask("手机 138 1234 5678", &defaults));
        assert!(!should_mask("流水号 91381234567890", &defaults));
        assert!(!should_mask("13812345678", &json!({"Modes":{"Mobile":1}})));
        assert!(!should_mask("a@example.com", &json!({"Modes":{"Email":2}})));
    }
}
