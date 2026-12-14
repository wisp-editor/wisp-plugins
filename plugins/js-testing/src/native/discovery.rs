use super::Kind;
use crate::{Case, tree::generated};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use wisp_sdk::{Result, workspace};

const QUERY: &str = r#"
(call_expression
  function: [(identifier) (member_expression)] @function
  arguments: (arguments . (string) @title)
  (#match? @function "^(test|it|describe|suite|Deno[.]test)$")) @call
"#;

fn owner(root: &Path, file: &Path) -> Option<PathBuf> {
    file.parent()?
        .ancestors()
        .take_while(|p| p.starts_with(root))
        .find(|p| {
            ["package.json", "deno.json", "deno.jsonc"]
                .iter()
                .any(|marker| p.join(marker).is_file())
        })
        .map(Path::to_owned)
}

fn applies(kind: Kind, dir: &Path) -> bool {
    if kind == Kind::Deno && (dir.join("deno.json").is_file() || dir.join("deno.jsonc").is_file()) {
        return true;
    }
    let Ok(bytes) = std::fs::read(dir.join("package.json")) else {
        return false;
    };
    let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    let mut words = data["scripts"]["test"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace();
    match kind {
        Kind::Mocha => ["dependencies", "devDependencies"]
            .iter()
            .any(|k| data[*k]["mocha"].is_string()),
        Kind::Node => words.next() == Some("node") && words.any(|s| s == "--test"),
        Kind::Bun | Kind::Deno => {
            words.next() == Some(kind.runtime()) && words.next() == Some("test")
        }
    }
}

pub(super) fn collect(kind: Kind, root: &Path) -> Result<Vec<Case>> {
    let mut cases = Vec::new();
    let mut packages = BTreeMap::new();
    let files = workspace::find_files(
        [
            "**/*.{test,spec}.{js,jsx,cjs,mjs,ts,tsx,mts,cts}",
            "**/test/**/*.{js,ts,mjs,cjs}",
            "**/*_test.{js,ts}",
        ],
        4097,
    )?;
    if files.len() > 4096 {
        return Err("Too many test files. Open a smaller project.".into());
    }
    for file in files {
        let Ok(relative) = file.strip_prefix(root) else {
            continue;
        };
        if generated(relative) {
            continue;
        }
        let Some(dir) = owner(root, &file) else {
            continue;
        };
        if !*packages
            .entry(dir.clone())
            .or_insert_with(|| applies(kind, &dir))
        {
            continue;
        }
        let mut suites = Vec::new();
        for hit in workspace::query(&file, QUERY)? {
            let (Some(function), Some(title), Some(call)) = (
                hit.capture("function"),
                hit.capture("title"),
                hit.capture("call"),
            ) else {
                continue;
            };
            let start = (call.range.start.line, call.range.start.column);
            suites.retain(|(end, _)| *end > start);
            let Some(name) = literal(&title.text) else {
                continue;
            };
            if matches!(function.text.as_str(), "describe" | "suite") {
                suites.push(((call.range.end.line, call.range.end.column), name));
                continue;
            }
            if (kind == Kind::Deno) != (function.text == "Deno.test") {
                continue;
            }
            let titles = suites
                .iter()
                .map(|(_, name)| name.as_str())
                .chain([name.as_str()])
                .collect::<Vec<_>>();
            let mut case = Case::new(&dir, &file, &titles.join(" > "), start.0)?;
            case.selector = titles.join(" ");
            cases.push(case);
        }
    }
    Ok(cases)
}

fn literal(text: &str) -> Option<String> {
    if text.starts_with('"') {
        return serde_json::from_str(text).ok();
    }
    let raw = text.strip_prefix('\'')?.strip_suffix('\'')?;
    let json = raw.replace("\\'", "'").replace('"', "\\\"");
    serde_json::from_str(&format!(r#""{json}""#)).ok()
}
