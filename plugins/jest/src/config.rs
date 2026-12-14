//! Settings as the manifest declares them, the run mode they describe, and
//! the Jest workspaces (the project, or each virtual folder) they make.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

/// The plugin's settings, as `settings::get` reads them.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Settings {
    pub enable: bool,
    pub jest_command_line: String,
    pub root_path: String,
    pub node_env: BTreeMap<String, String>,
    pub run_mode: Value,
    pub monitor_long_run: Value,
    pub use_dashed_args: bool,
    pub use_jest30: bool,
    pub virtual_folders: Value,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enable: true,
            jest_command_line: String::new(),
            root_path: String::new(),
            node_env: BTreeMap::new(),
            run_mode: json!("watch"),
            monitor_long_run: json!(60000),
            use_dashed_args: false,
            use_jest30: false,
            virtual_folders: Value::Null,
        }
    }
}

/// When tests run on their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeKind {
    Watch,
    OnSave,
    OnDemand,
}

impl ModeKind {
    pub fn name(self) -> &'static str {
        match self {
            ModeKind::Watch => "watch",
            ModeKind::OnSave => "on-save",
            ModeKind::OnDemand => "on-demand",
        }
    }
}

/// vscode-jest's `JestRunMode`: a type and its options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunMode {
    pub kind: ModeKind,
    pub test_file_only: bool,
    pub coverage: bool,
    pub deferred: bool,
    pub run_all_tests_on_startup: bool,
}

impl RunMode {
    pub fn new(kind: ModeKind) -> Self {
        RunMode {
            kind,
            test_file_only: false,
            coverage: false,
            deferred: false,
            run_all_tests_on_startup: false,
        }
    }

    /// Reads a `run_mode` value: one of the predefined names, an object
    /// with `type` and options, or null for the default, `watch`. A value
    /// it can't read gives the default and says why.
    pub fn parse(value: &Value) -> (RunMode, Option<String>) {
        let fallback = RunMode::new(ModeKind::Watch);
        match value {
            Value::Null => (fallback, None),
            Value::String(name) => match name.as_str() {
                "deferred" => {
                    let mut mode = RunMode::new(ModeKind::OnDemand);
                    mode.deferred = true;
                    (mode, None)
                }
                other => match kind_from(other) {
                    Some(kind) => (RunMode::new(kind), None),
                    None => (
                        fallback,
                        Some(format!(
                            "runMode `{other}` is not a run mode. Use watch, on-save, on-demand or deferred."
                        )),
                    ),
                },
            },
            Value::Object(fields) => {
                let Some(kind) = fields
                    .get("type")
                    .and_then(Value::as_str)
                    .and_then(kind_from)
                else {
                    return (
                        fallback,
                        Some("runMode needs a `type` of watch, on-save or on-demand.".to_owned()),
                    );
                };
                let flag = |key: &str| fields.get(key).and_then(Value::as_bool).unwrap_or(false);
                let mut mode = RunMode::new(kind);
                mode.coverage = flag("coverage");
                mode.deferred = flag("deferred");
                mode.run_all_tests_on_startup = flag("runAllTestsOnStartup");
                if kind == ModeKind::OnSave {
                    mode.test_file_only = flag("testFileOnly");
                } else if fields.contains_key("testFileOnly") {
                    return (mode, Some(
                        "runMode's `testFileOnly` applies only to type on-save, so it is left out.".to_owned(),
                    ));
                }
                (mode, None)
            }
            _ => (
                fallback,
                Some(
                    "runMode must be a name such as \"watch\" or an object with a `type`."
                        .to_owned(),
                ),
            ),
        }
    }

    /// The value Save Current RunMode writes: a predefined name when the
    /// mode has no options, an object otherwise.
    pub fn to_value(&self) -> Value {
        let plain = !self.coverage && !self.run_all_tests_on_startup && !self.test_file_only;
        if plain && self.deferred && self.kind == ModeKind::OnDemand {
            return json!("deferred");
        }
        if plain && !self.deferred {
            return json!(self.kind.name());
        }
        let mut object = serde_json::Map::new();
        object.insert("type".into(), json!(self.kind.name()));
        if self.test_file_only {
            object.insert("testFileOnly".into(), json!(true));
        }
        if self.coverage {
            object.insert("coverage".into(), json!(true));
        }
        if self.deferred {
            object.insert("deferred".into(), json!(true));
        }
        if self.run_all_tests_on_startup {
            object.insert("runAllTestsOnStartup".into(), json!(true));
        }
        Value::Object(object)
    }

    /// How the status item and the chooser name the mode.
    pub fn label(&self) -> String {
        let mut label = if self.deferred {
            "deferred".to_owned()
        } else {
            self.kind.name().to_owned()
        };
        if self.deferred && self.kind != ModeKind::OnDemand {
            label = format!("{} (deferred)", self.kind.name());
        }
        if self.kind == ModeKind::OnSave && self.test_file_only {
            label.push_str(" (test files)");
        }
        label
    }
}

fn kind_from(name: &str) -> Option<ModeKind> {
    match name {
        "watch" => Some(ModeKind::Watch),
        "on-save" => Some(ModeKind::OnSave),
        "on-demand" => Some(ModeKind::OnDemand),
        _ => None,
    }
}

/// Reads `monitor_long_run`: milliseconds above 0, or "off". Anything else
/// gives the default, 60000, and says why.
pub fn parse_monitor(value: &Value) -> (Option<u64>, Option<String>) {
    match value {
        Value::String(text) if text == "off" => (None, None),
        Value::Number(n) if n.as_u64().is_some_and(|n| n > 0) => (n.as_u64(), None),
        Value::String(text) if text.parse::<u64>().is_ok_and(|n| n > 0) => {
            (text.parse().ok(), None)
        }
        Value::Null => (Some(60000), None),
        other => (
            Some(60000),
            Some(format!(
                "monitorLongRun `{other}` must be a number of milliseconds above 0 or \"off\"; using 60000."
            )),
        ),
    }
}

/// One Jest workspace: the project itself, or a virtual folder in it.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceConfig {
    /// The virtual folder's name, or none for the project itself.
    pub name: Option<String>,
    pub enable: bool,
    pub jest_command_line: String,
    /// The Jest root relative to the project, `.` for the project's root.
    pub root: String,
    pub node_env: BTreeMap<String, String>,
    pub run_mode: RunMode,
    pub monitor_long_run: Option<u64>,
    pub use_dashed_args: bool,
    pub use_jest30: bool,
}

/// Normalizes a `rootPath` to a path relative to the project: empty and
/// `.` are the root, a leading `/` or `./` is dropped, and a path that
/// climbs out with `..` is refused.
pub fn normalize_root(root_path: &str, project_root: &str) -> Result<String, String> {
    let mut path = root_path.trim();
    if let Some(inside) = path.strip_prefix(project_root) {
        path = inside;
    }
    let parts: Vec<&str> = path
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.contains(&"..") {
        return Err(format!(
            "rootPath `{root_path}` leaves the project. Name a folder inside it."
        ));
    }
    if parts.is_empty() {
        Ok(".".to_owned())
    } else {
        Ok(parts.join("/"))
    }
}

/// Sets `runMode` in each virtual folder `mode_of` has a mode for, by the
/// folder's `name`. The folders' other keys keep their values and order,
/// and `runMode` keeps its place when the folder already has it.
pub fn set_folder_run_modes(folders: &mut [Value], mode_of: impl Fn(&str) -> Option<Value>) {
    for folder in folders {
        let Some(mode) = folder
            .get("name")
            .and_then(Value::as_str)
            .and_then(&mode_of)
        else {
            continue;
        };
        if let Some(fields) = folder.as_object_mut() {
            fields.insert("runMode".into(), mode);
        }
    }
}

/// Deduplicate marker aliases. A config at the root already manages the
/// entire project (possibly using Jest's projects option).
pub fn package_roots(project: &std::path::Path, markers: &[std::path::PathBuf]) -> Vec<String> {
    let mut roots = std::collections::BTreeSet::new();
    for marker in markers {
        let Ok(relative) = marker.strip_prefix(project) else {
            continue;
        };
        let Some(dir) = relative.parent() else {
            continue;
        };
        if dir.as_os_str().is_empty() {
            return Vec::new();
        }
        if dir.components().all(
            |part| matches!(part, std::path::Component::Normal(name) if name != "node_modules"),
        ) {
            roots.insert(dir.to_string_lossy().into_owned());
        }
    }
    roots.into_iter().collect()
}

/// The workspaces the settings describe, with the problems found reading
/// them. With `virtual_folders`, one per folder, each inheriting the
/// plugin's settings and overriding them with its own vscode-jest keys.
pub fn workspaces(settings: &Settings, project_root: &str) -> (Vec<WorkspaceConfig>, Vec<String>) {
    let mut problems = Vec::new();
    let (run_mode, problem) = RunMode::parse(&settings.run_mode);
    problems.extend(problem);
    let (monitor, problem) = parse_monitor(&settings.monitor_long_run);
    problems.extend(problem);
    let root = match normalize_root(&settings.root_path, project_root) {
        Ok(root) => root,
        Err(problem) => {
            problems.push(problem);
            ".".to_owned()
        }
    };
    let base = WorkspaceConfig {
        name: None,
        enable: settings.enable,
        jest_command_line: settings.jest_command_line.clone(),
        root,
        node_env: settings.node_env.clone(),
        run_mode,
        monitor_long_run: monitor,
        use_dashed_args: settings.use_dashed_args,
        use_jest30: settings.use_jest30,
    };
    let folders = match &settings.virtual_folders {
        Value::Null => return (vec![base], problems),
        Value::Array(folders) if folders.is_empty() => return (vec![base], problems),
        Value::Array(folders) => folders,
        _ => {
            problems.push("virtualFolders must be a list of objects with a `name`.".to_owned());
            return (vec![base], problems);
        }
    };
    let mut out: Vec<WorkspaceConfig> = Vec::new();
    for (index, folder) in folders.iter().enumerate() {
        let Some(fields) = folder.as_object() else {
            problems.push(format!(
                "virtualFolders[{}] must be an object with a `name`.",
                index + 1
            ));
            continue;
        };
        let Some(name) = fields
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.trim().is_empty())
        else {
            problems.push(format!("virtualFolders[{}] needs a `name`.", index + 1));
            continue;
        };
        if out.iter().any(|w| w.name.as_deref() == Some(name)) {
            problems.push(format!(
                "virtualFolders has `{name}` twice. Give each folder its own name."
            ));
            continue;
        }
        let mut config = base.clone();
        config.name = Some(name.to_owned());
        let text = |key: &str| fields.get(key).and_then(Value::as_str);
        let flag = |key: &str| fields.get(key).and_then(Value::as_bool);
        if let Some(enable) = flag("enable") {
            config.enable = enable;
        }
        if let Some(line) = text("jestCommandLine") {
            config.jest_command_line = line.to_owned();
        }
        if let Some(root_path) = text("rootPath") {
            match normalize_root(root_path, project_root) {
                Ok(root) => config.root = root,
                Err(problem) => problems.push(format!("virtualFolders `{name}`: {problem}")),
            }
        }
        if let Some(env) = fields.get("nodeEnv").and_then(Value::as_object) {
            for (key, value) in env {
                if let Some(value) = value.as_str() {
                    config.node_env.insert(key.clone(), value.to_owned());
                }
            }
        }
        if let Some(mode) = fields.get("runMode") {
            let (mode, problem) = RunMode::parse(mode);
            config.run_mode = mode;
            problems.extend(problem.map(|p| format!("virtualFolders `{name}`: {p}")));
        }
        if let Some(monitor) = fields.get("monitorLongRun") {
            let (monitor, problem) = parse_monitor(monitor);
            config.monitor_long_run = monitor;
            problems.extend(problem.map(|p| format!("virtualFolders `{name}`: {p}")));
        }
        if let Some(dashed) = flag("useDashedArgs") {
            config.use_dashed_args = dashed;
        }
        if let Some(jest30) = flag("useJest30") {
            config.use_jest30 = jest30;
        }
        out.push(config);
    }
    if out.is_empty() {
        return (vec![base], problems);
    }
    (out, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predefined_run_modes() {
        assert_eq!(RunMode::parse(&json!("watch")).0.kind, ModeKind::Watch);
        assert_eq!(RunMode::parse(&Value::Null).0.kind, ModeKind::Watch);
        let deferred = RunMode::parse(&json!("deferred")).0;
        assert_eq!(deferred.kind, ModeKind::OnDemand);
        assert!(deferred.deferred);
        assert_eq!(deferred.to_value(), json!("deferred"));
        assert_eq!(
            RunMode::parse(&json!("on-save")).0.to_value(),
            json!("on-save")
        );
        let (mode, problem) = RunMode::parse(&json!("often"));
        assert_eq!(mode.kind, ModeKind::Watch);
        assert!(problem.unwrap().contains("often"));
    }

    #[test]
    fn run_mode_objects_round_trip() {
        let value = json!({"type": "on-save", "testFileOnly": true, "coverage": true});
        let (mode, problem) = RunMode::parse(&value);
        assert!(problem.is_none());
        assert!(mode.test_file_only && mode.coverage);
        assert_eq!(mode.to_value(), value);
        assert_eq!(mode.label(), "on-save (test files)");
        let (mode, problem) = RunMode::parse(&json!({"type": "watch", "testFileOnly": true}));
        assert!(!mode.test_file_only);
        assert!(problem.is_some());
        let (mode, _) = RunMode::parse(&json!({"type": "on-save", "deferred": true}));
        assert_eq!(mode.label(), "on-save (deferred)");
        assert_eq!(
            mode.to_value(),
            json!({"type": "on-save", "deferred": true})
        );
    }

    #[test]
    fn monitor_values() {
        assert_eq!(parse_monitor(&json!(120000)).0, Some(120000));
        assert_eq!(parse_monitor(&json!("off")).0, None);
        let (value, problem) = parse_monitor(&json!(0));
        assert_eq!(value, Some(60000));
        assert!(problem.is_some());
    }

    #[test]
    fn roots_stay_inside() {
        assert_eq!(normalize_root("", "/p"), Ok(".".into()));
        assert_eq!(
            normalize_root("./packages/app/", "/p"),
            Ok("packages/app".into())
        );
        assert_eq!(normalize_root("/apps/web", "/p"), Ok("apps/web".into()));
        assert_eq!(normalize_root("/p/apps/web", "/p"), Ok("apps/web".into()));
        assert!(normalize_root("../other", "/p").is_err());
    }

    #[test]
    fn virtual_folders_inherit_and_override() {
        let settings = Settings {
            jest_command_line: "yarn test".into(),
            run_mode: json!("watch"),
            virtual_folders: json!([
                {"name": "unit"},
                {"name": "integration", "runMode": "on-demand", "jestCommandLine": "yarn test --config=jest.int.js", "rootPath": "packages/app"},
                {"name": "unit"},
                {"rootPath": "x"}
            ]),
            ..Settings::default()
        };
        let (folders, problems) = workspaces(&settings, "/p");
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].name.as_deref(), Some("unit"));
        assert_eq!(folders[0].jest_command_line, "yarn test");
        assert_eq!(folders[0].run_mode.kind, ModeKind::Watch);
        assert_eq!(folders[1].run_mode.kind, ModeKind::OnDemand);
        assert_eq!(folders[1].root, "packages/app");
        assert_eq!(problems.len(), 2);
    }

    #[test]
    fn folder_run_modes_keep_key_order() {
        let text = r#"[{"name":"alpha","rootPath":"packages/alpha"},{"name":"beta","rootPath":"packages/beta","runMode":"on-save","nodeEnv":{"MY_VAR":"beta-env"}},{"rootPath":"x"}]"#;
        let mut folders: Vec<Value> = serde_json::from_str(text).unwrap();
        let mode = RunMode {
            test_file_only: true,
            ..RunMode::new(ModeKind::OnSave)
        };
        set_folder_run_modes(&mut folders, |name| match name {
            "alpha" => Some(mode.to_value()),
            "beta" => Some(json!("on-save")),
            _ => None,
        });
        assert_eq!(
            serde_json::to_string(&folders).unwrap(),
            r#"[{"name":"alpha","rootPath":"packages/alpha","runMode":{"type":"on-save","testFileOnly":true}},{"name":"beta","rootPath":"packages/beta","runMode":"on-save","nodeEnv":{"MY_VAR":"beta-env"}},{"rootPath":"x"}]"#
        );
    }
}

#[test]
fn nested_configs_are_distinct_unless_a_root_config_owns_them() {
    let root = std::path::Path::new("/project");
    let mut markers = vec![
        root.join("api/jest.config.ts"),
        root.join("api/jest.json"),
        root.join("node_modules/vendor/jest.json"),
        root.join("app/jest.config.cjs"),
    ];
    assert_eq!(package_roots(root, &markers), ["api", "app"]);
    markers.push(root.join("jest.config.js"));
    assert!(package_roots(root, &markers).is_empty());
}
