use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
pub(crate) struct Rule {
    action: String,
    #[serde(default)]
    os: Option<RuleOs>,
    #[serde(default)]
    features: Option<HashMap<String, bool>>,
}

#[derive(Debug, Deserialize)]
struct RuleOs {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arch: Option<String>,
}

pub(crate) fn library_allowed(name: &str, rules: &[Rule]) -> bool {
    rules_allow(rules, true)
        && (!is_native_artifact(name) || native_artifact_for_current_arch(name))
}

pub(crate) fn native_artifact_for_current_arch(name: &str) -> bool {
    let Some(classifier) = name.rsplit(':').next() else {
        return false;
    };
    match std::env::consts::ARCH {
        "x86" => classifier == "natives-windows-x86",
        "aarch64" => classifier == "natives-windows-arm64",
        _ => classifier == "natives-windows" || classifier == "natives-windows-x86_64",
    }
}

fn is_native_artifact(name: &str) -> bool {
    name.rsplit(':')
        .next()
        .is_some_and(|classifier| classifier.starts_with("natives-"))
}

pub(crate) fn rules_allow(rules: &[Rule], custom_resolution: bool) -> bool {
    if rules.is_empty() {
        return true;
    }
    let mut allowed = false;
    for rule in rules {
        let os_matches = rule.os.as_ref().is_none_or(|os| {
            os.name.as_deref().is_none_or(|name| name == "windows")
                && os.arch.as_deref().is_none_or(arch_matches)
        });
        let features_match = rule.features.as_ref().is_none_or(|features| {
            features.iter().all(|(name, expected)| {
                let actual = name == "has_custom_resolution" && custom_resolution;
                actual == *expected
            })
        });
        if os_matches && features_match {
            allowed = rule.action == "allow";
        }
    }
    allowed
}

fn arch_matches(value: &str) -> bool {
    match std::env::consts::ARCH {
        "x86_64" => matches!(value, "x86_64" | "amd64" | "64"),
        "aarch64" => matches!(value, "aarch64" | "arm64"),
        "x86" => matches!(value, "x86" | "i386" | "32"),
        other => value == other,
    }
}

pub(crate) fn windows_arch() -> &'static str {
    if cfg!(target_pointer_width = "64") {
        "64"
    } else {
        "32"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_rules_handle_aliases_and_last_matching_rule() {
        let rules: Vec<Rule> = serde_json::from_str(
            r#"[
            {"action":"allow","os":{"name":"windows"}},
            {"action":"disallow","os":{"name":"linux"}},
            {"action":"disallow","os":{"arch":"amd64"}}
        ]"#,
        )
        .unwrap();
        assert!(library_allowed("org:demo:1", &rules[..2]));
        assert_eq!(
            library_allowed("org:demo:1", &rules),
            !cfg!(target_arch = "x86_64")
        );
        assert_eq!(arch_matches("x86"), cfg!(target_arch = "x86"));
        assert_eq!(arch_matches("arm64"), cfg!(target_arch = "aarch64"));
    }

    #[test]
    fn skip_incompatible_native_artifacts_but_keep_legacy_classifier_libraries() {
        assert!(library_allowed("org.lwjgl:lwjgl:3", &[]));
        assert!(!library_allowed("org.lwjgl:lwjgl:3:natives-linux", &[]));
        assert_eq!(
            library_allowed("org.lwjgl:lwjgl:3:natives-windows-x86", &[]),
            cfg!(target_arch = "x86")
        );
    }
}
