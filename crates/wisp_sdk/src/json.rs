//! JSON to Rust types, with errors that name the key that failed.

use serde::de::DeserializeOwned;

/// Parses `text` as `T`. The error names the key path that failed, such
/// as "`run_mode`: unknown variant `watch`, expected `on-demand` or
/// `on-save`", without serde_json's line and column, which say nothing in
/// JSON the plugin didn't write by hand.
pub(crate) fn parse<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    serde_path_to_error::deserialize(&mut deserializer).map_err(|error| {
        let path = error.path().to_string();
        let inner = error.into_inner();
        let mut message = inner.to_string();
        let position = format!(" at line {} column {}", inner.line(), inner.column());
        if let Some(stripped) = message.strip_suffix(&position) {
            message.truncate(stripped.len());
        }
        if path == "." {
            message
        } else {
            format!("`{path}`: {message}")
        }
    })
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize, PartialEq)]
    struct Settings {
        mode: Mode,
        args: Vec<String>,
    }

    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(rename_all = "kebab-case")]
    enum Mode {
        OnDemand,
        OnSave,
    }

    #[test]
    fn errors_name_the_key_path() {
        let error = parse::<Settings>(r#"{"mode": "watch", "args": []}"#).unwrap_err();
        assert_eq!(
            error,
            "`mode`: unknown variant `watch`, expected `on-demand` or `on-save`"
        );
        let error = parse::<Settings>(r#"{"mode": "on-save", "args": ["a", 3]}"#).unwrap_err();
        assert_eq!(
            error,
            "`args[1]`: invalid type: integer `3`, expected a string"
        );
        let error = parse::<Settings>(r#"{"args": []}"#).unwrap_err();
        assert_eq!(error, "missing field `mode`");
        assert_eq!(
            parse::<Settings>(r#"{"mode": "on-demand", "args": ["--ci"]}"#),
            Ok(Settings {
                mode: Mode::OnDemand,
                args: vec!["--ci".into()],
            })
        );
    }
}
