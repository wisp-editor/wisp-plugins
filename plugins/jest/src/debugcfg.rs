//! Debug configurations for js-debug: vscode-jest's `vscode-jest-tests.v2`
//! from the project's launch files (`.wisp/launch.json`, then
//! `.vscode/launch.json`, as Wisp's debugger reads them) when one has it, or
//! one generated from the Jest command line, with the `${jest.*}` variables
//! replaced.

use serde_json::{Map, Value, json};

/// The values of the variables a configuration may use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vars {
    /// `${jest.testFile}`: the test file's absolute path.
    pub test_file: Option<String>,
    /// `${jest.testNamePattern}`: the test's full name as a pattern.
    pub test_name_pattern: Option<String>,
    /// `${jest.testFilePattern}`: the test file's path as a pattern.
    pub test_file_pattern: Option<String>,
    /// `${workspaceFolder}`: the project's absolute root.
    pub workspace_folder: String,
}

/// The configuration vscode-jest generates: Jest in band, without watch,
/// for one test name in one file. `words` is the command line (program
/// first, relative to the project when a path), `cwd` the Jest root.
pub fn generated(words: &[String], project_root: &str, cwd: &str, dashed: bool) -> Value {
    let flag = |camel: &str, dashed_name: &str| {
        if dashed {
            dashed_name.to_owned()
        } else {
            camel.to_owned()
        }
    };
    let mut args: Vec<Value> = Vec::new();
    let mut config = Map::new();
    config.insert("type".into(), json!("node"));
    config.insert("name".into(), json!("vscode-jest-tests.v2"));
    config.insert("request".into(), json!("launch"));
    let (program, rest) = words
        .split_first()
        .map(|(p, r)| (p.as_str(), r))
        .unwrap_or(("jest", &[]));
    if program.contains('/') {
        let absolute = if program.starts_with('/') {
            program.to_owned()
        } else {
            format!("{project_root}/{program}")
        };
        config.insert("program".into(), json!(absolute));
    } else {
        config.insert("runtimeExecutable".into(), json!(program));
    }
    args.extend(rest.iter().map(|a| json!(a)));
    args.push(json!(flag("--runInBand", "--run-in-band")));
    args.push(json!(flag("--watchAll=false", "--watch-all=false")));
    args.push(json!(flag("--testNamePattern", "--test-name-pattern")));
    args.push(json!("${jest.testNamePattern}"));
    args.push(json!(flag("--runTestsByPath", "--run-tests-by-path")));
    args.push(json!("${jest.testFile}"));
    config.insert("args".into(), Value::Array(args));
    config.insert("cwd".into(), json!(cwd));
    config.insert("console".into(), json!("integratedTerminal"));
    config.insert("internalConsoleOptions".into(), json!("neverOpen"));
    config.insert("disableOptimisticBPs".into(), json!(true));
    Value::Object(config)
}

/// Removes `//` and `/* */` comments and trailing commas, as VS Code
/// accepts them in `launch.json`.
pub fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            (',', _) => {
                let rest: String = chars.clone().collect();
                let next = strip_leading_comments(&rest);
                if !next.starts_with(['}', ']']) {
                    out.push(',');
                }
            }
            _ => out.push(c),
        }
    }
    out
}

fn strip_leading_comments(text: &str) -> &str {
    let mut rest = text.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("//") {
            rest = after
                .split_once('\n')
                .map(|(_, r)| r)
                .unwrap_or("")
                .trim_start();
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after
                .split_once("*/")
                .map(|(_, r)| r)
                .unwrap_or("")
                .trim_start();
        } else {
            return rest;
        }
    }
}

/// The launch files Wisp's debugger reads, relative to the project, in its
/// order.
pub const LAUNCH_FILES: [&str; 2] = [".wisp/launch.json", ".vscode/launch.json"];

/// The `vscode-jest-tests.v2` configuration in the launch files, given as
/// `(path, text)` in [`LAUNCH_FILES`]'s order, with the path of the file it
/// is in: the one named for the workspace (`vscode-jest-tests.v2.<name>`)
/// in any file first, then the plain one, each looked up as Wisp's debugger
/// does (the earlier file first, and in a file the first configuration with
/// the name). A file that can't be read is left out, and its problem
/// returned.
pub fn from_launch_files(
    files: &[(&str, &str)],
    workspace: Option<&str>,
) -> (Option<(String, Value)>, Vec<String>) {
    let mut problems = Vec::new();
    let mut configurations: Vec<(&str, Vec<Value>)> = Vec::new();
    for (path, text) in files {
        match serde_json::from_str::<Value>(&strip_jsonc(text)) {
            Ok(launch) => configurations.push((
                path,
                launch
                    .get("configurations")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            )),
            Err(e) => problems.push(format!("{path} can't be read: {e}")),
        }
    }
    let named = |name: &str| {
        configurations.iter().find_map(|(path, file)| {
            file.iter()
                .find(|c| c.get("name").and_then(Value::as_str) == Some(name))
                .map(|c| ((*path).to_owned(), c.clone()))
        })
    };
    let found = workspace
        .and_then(|workspace| named(&format!("vscode-jest-tests.v2.{workspace}")))
        .or_else(|| named("vscode-jest-tests.v2"));
    (found, problems)
}

/// Replaces the variables in every string of `config`, dropping an
/// argument whose variable has no value, with the flag before it.
pub fn substitute(config: &mut Value, vars: &Vars) {
    if let Some(args) = config.get_mut("args").and_then(Value::as_array_mut) {
        let mut kept: Vec<Value> = Vec::new();
        for arg in args.drain(..) {
            let missing = arg.as_str().is_some_and(|a| {
                (a.contains("${jest.testFile}") && vars.test_file.is_none())
                    || (a.contains("${jest.testNamePattern}") && vars.test_name_pattern.is_none())
                    || (a.contains("${jest.testFilePattern}") && vars.test_file_pattern.is_none())
            });
            if missing {
                if kept
                    .last()
                    .and_then(Value::as_str)
                    .is_some_and(|f| f.starts_with('-') && !f.contains('='))
                {
                    kept.pop();
                }
                continue;
            }
            kept.push(arg);
        }
        *args = kept;
    }
    replace(config, vars);
}

fn replace(value: &mut Value, vars: &Vars) {
    match value {
        Value::String(text) => {
            let mut out = text.replace("${workspaceFolder}", &vars.workspace_folder);
            for (name, value) in [
                ("${jest.testFile}", &vars.test_file),
                ("${jest.testNamePattern}", &vars.test_name_pattern),
                ("${jest.testFilePattern}", &vars.test_file_pattern),
            ] {
                out = out.replace(name, value.as_deref().unwrap_or(""));
            }
            *text = out;
        }
        Value::Array(items) => items.iter_mut().for_each(|v| replace(v, vars)),
        Value::Object(fields) => fields.values_mut().for_each(|v| replace(v, vars)),
        _ => {}
    }
}

/// One line for the log about a configuration about to start: its session
/// `name`, where it came from, `program` (or `runtimeExecutable`), `args`,
/// `cwd`, and the names of `env`'s variables without their values.
pub fn describe(name: &str, source: &str, config: &Value) -> String {
    let text = |key: &str| config.get(key).and_then(Value::as_str);
    let program = match (text("program"), text("runtimeExecutable")) {
        (Some(program), _) => format!("program {program}"),
        (None, Some(runtime)) => format!("runtimeExecutable {runtime}"),
        (None, None) => "no program".to_owned(),
    };
    let args = config
        .get("args")
        .map_or_else(|| "[]".to_owned(), Value::to_string);
    let cwd = text("cwd").unwrap_or("not set");
    let env = match config.get("env").and_then(Value::as_object) {
        Some(env) if !env.is_empty() => env
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => "none".to_owned(),
    };
    format!("debug `{name}` from {source}: {program}, args {args}, cwd {cwd}, env {env}")
}

/// Splits a configuration into the adapter type Wisp takes (`node` is
/// js-debug's `pwa-node`) and the rest, without `type`, `name` and the
/// per-platform overrides.
pub fn split_type(mut config: Value) -> (String, Value) {
    let Some(fields) = config.as_object_mut() else {
        return ("pwa-node".into(), config);
    };
    let kind = fields
        .remove("type")
        .and_then(|t| t.as_str().map(str::to_owned))
        .unwrap_or_else(|| "node".into());
    fields.remove("name");
    for platform in ["windows", "osx", "linux"] {
        fields.remove(platform);
    }
    let kind = if kind == "node" {
        "pwa-node".to_owned()
    } else {
        kind
    };
    (kind, config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_from_command_lines() {
        let words = vec!["node_modules/.bin/jest".to_owned()];
        let config = generated(&words, "/p", "/p", false);
        assert_eq!(config["program"], json!("/p/node_modules/.bin/jest"));
        let words: Vec<String> = ["npm", "test", "--"].map(String::from).to_vec();
        let config = generated(&words, "/p", "/p/app", true);
        assert_eq!(config["runtimeExecutable"], json!("npm"));
        assert_eq!(config["args"][0], json!("test"));
        assert_eq!(config["args"][3], json!("--watch-all=false"));
        assert_eq!(config["cwd"], json!("/p/app"));
    }

    #[test]
    fn substitutes_and_drops_missing() {
        let mut config = generated(&["jest".to_owned()], "/p", "${workspaceFolder}", false);
        substitute(
            &mut config,
            &Vars {
                test_file: Some("/p/a.test.js".into()),
                test_name_pattern: None,
                test_file_pattern: None,
                workspace_folder: "/p".into(),
            },
        );
        assert_eq!(
            config["args"],
            json!([
                "--runInBand",
                "--watchAll=false",
                "--runTestsByPath",
                "/p/a.test.js"
            ])
        );
        assert_eq!(config["cwd"], json!("/p"));
        let (kind, rest) = split_type(config);
        assert_eq!(kind, "pwa-node");
        assert!(rest.get("name").is_none());
    }

    #[test]
    fn reads_launch_json_with_comments() {
        let text = r#"{
          // VS Code's launch file
          "configurations": [
            { "name": "other", "type": "node", },
            { "name": "vscode-jest-tests.v2", "type": "node", "args": ["--testNamePattern", "${jest.testNamePattern}", /* why */ "--testPathPattern", "${jest.testFilePattern}",], "url": "http://x//y" },
          ],
        }"#;
        let (found, problems) = from_launch_files(&[(".vscode/launch.json", text)], Some("unit"));
        assert!(problems.is_empty());
        let (path, found) = found.unwrap();
        assert_eq!(path, ".vscode/launch.json");
        assert_eq!(found["url"], json!("http://x//y"));
        let mut found = found;
        substitute(
            &mut found,
            &Vars {
                test_file: None,
                test_name_pattern: Some("^a$".into()),
                test_file_pattern: Some("a\\.js$".into()),
                workspace_folder: "/p".into(),
            },
        );
        assert_eq!(
            found["args"],
            json!(["--testNamePattern", "^a$", "--testPathPattern", "a\\.js$"])
        );
    }

    #[test]
    fn describes_a_configuration_in_one_line() {
        let config = json!({
            "program": "/p/node_modules/.bin/jest",
            "args": ["--runInBand", "--testNamePattern", "^a b$"],
            "cwd": "/p",
            "env": {"NODE_ENV": "test", "SECRET": "hidden"},
        });
        assert_eq!(
            describe(
                "Debug a b",
                ".vscode/launch.json `vscode-jest-tests.v2`",
                &config
            ),
            r#"debug `Debug a b` from .vscode/launch.json `vscode-jest-tests.v2`: program /p/node_modules/.bin/jest, args ["--runInBand","--testNamePattern","^a b$"], cwd /p, env NODE_ENV, SECRET"#
        );
        let config = json!({"runtimeExecutable": "npx"});
        assert_eq!(
            describe("Debug x", "the Jest command line", &config),
            "debug `Debug x` from the Jest command line: runtimeExecutable npx, args [], cwd not set, env none"
        );
    }

    #[test]
    fn launch_files_follow_wisps_order() {
        let wisp = r#"{ "configurations": [
          { "name": "vscode-jest-tests.v2", "from": "wisp" },
          { "name": "vscode-jest-tests.v2", "from": "wisp, second" },
        ] }"#;
        let vscode = r#"{ "configurations": [
          { "name": "vscode-jest-tests.v2", "from": "vscode" },
          { "name": "vscode-jest-tests.v2.app", "from": "vscode, app" },
        ] }"#;
        let from = |files: &[(&str, &str)], workspace| {
            let (found, problems) = from_launch_files(files, workspace);
            (
                found.map(|(path, c)| format!("{path}: {}", c["from"].as_str().unwrap())),
                problems.len(),
            )
        };
        let both = [(".wisp/launch.json", wisp), (".vscode/launch.json", vscode)];
        assert_eq!(
            from(&both, None),
            (Some(".wisp/launch.json: wisp".into()), 0)
        );
        assert_eq!(
            from(&both, Some("app")),
            (Some(".vscode/launch.json: vscode, app".into()), 0)
        );
        assert_eq!(
            from(&both, Some("lib")),
            (Some(".wisp/launch.json: wisp".into()), 0)
        );
        let broken = [(".wisp/launch.json", "{"), (".vscode/launch.json", vscode)];
        assert_eq!(
            from(&broken, None),
            (Some(".vscode/launch.json: vscode".into()), 1)
        );
        assert!(
            from_launch_files(&broken, None).1[0].starts_with(".wisp/launch.json can't be read")
        );
        assert_eq!(from(&[], None), (None, 0));
    }
}
