//! Jest command lines: the user's `jestCommandLine` split into words, and
//! the arguments the plugin appends for each kind of run.

/// How Jest is started in one workspace, and which flag spelling it takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cli {
    /// The program, relative to the project's root when it is a path.
    pub program: String,
    /// Words of the command line after the program.
    pub args: Vec<String>,
    pub dashed: bool,
    pub jest30: bool,
}

/// What a run covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    All,
    /// Test files whose paths match a regular expression.
    Paths(String),
    /// Tests whose full names match `name`, in files matching `path`.
    Tests {
        path: String,
        name: String,
    },
    /// Tests that depend on this file, by absolute path.
    Related(String),
}

/// Whether the process keeps watching.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watch {
    No,
    /// `--watch`: in a git or hg repository, reruns tests related to changes.
    Changed,
    /// `--watchAll`: without one.
    All,
}

/// Splits a command line as a shell would, without running one.
pub fn split(line: &str) -> Result<Vec<String>, String> {
    shell_words::split(line).map_err(|e| format!("jestCommandLine `{line}` can't be read: {e}."))
}

impl Cli {
    /// The command for a workspace whose root is `root` (relative to the
    /// project, `.` for its root). An empty `command_line` runs the
    /// project's own `node_modules/.bin/jest` when `local_jest` says it
    /// exists, and `npx --no-install jest` otherwise. A relative program
    /// path is resolved against `root`, as a terminal there would.
    pub fn new(
        command_line: &str,
        root: &str,
        local_jest: bool,
        dashed: bool,
        jest30: bool,
    ) -> Result<Cli, String> {
        let mut words = if command_line.trim().is_empty() {
            if local_jest {
                vec![join(root, "node_modules/.bin/jest")]
            } else {
                vec![
                    "npx".to_owned(),
                    "--no-install".to_owned(),
                    "jest".to_owned(),
                ]
            }
        } else {
            let mut words = split(command_line)?;
            if words.is_empty() {
                return Err(
                    "jestCommandLine is empty. Leave it unset to find Jest in node_modules.".into(),
                );
            }
            if words[0].contains('/') && !words[0].starts_with('/') {
                words[0] = join(root, words[0].trim_start_matches("./"));
            }
            words
        };
        let program = words.remove(0);
        Ok(Cli {
            program,
            args: words,
            dashed,
            jest30,
        })
    }

    /// `--name` in Jest's camelCase, or dashed with `useDashedArgs`.
    pub fn flag(&self, name: &str) -> String {
        if self.dashed {
            let mut out = String::from("--");
            for c in name.chars() {
                if c.is_ascii_uppercase() {
                    out.push('-');
                    out.push(c.to_ascii_lowercase());
                } else {
                    out.push(c);
                }
            }
            out
        } else {
            format!("--{name}")
        }
    }

    fn path_flag(&self) -> String {
        self.flag(if self.jest30 {
            "testPathPatterns"
        } else {
            "testPathPattern"
        })
    }

    /// The arguments for a run that writes its results to `report`.
    pub fn run_args(
        &self,
        target: &Target,
        report: &str,
        coverage: bool,
        update_snapshot: bool,
        watch: Watch,
    ) -> Vec<String> {
        let mut args = self.args.clone();
        args.push(self.flag("testLocationInResults"));
        args.push(self.flag("json"));
        args.push(self.flag("useStderr"));
        args.push(self.flag("outputFile"));
        args.push(report.to_owned());
        match watch {
            Watch::No => args.push(format!("{}=false", self.flag("watchAll"))),
            Watch::Changed => args.push(self.flag("watch")),
            Watch::All => args.push(self.flag("watchAll")),
        }
        if coverage {
            args.push(self.flag("coverage"));
        }
        if update_snapshot {
            args.push(self.flag("updateSnapshot"));
        }
        match target {
            Target::All => {}
            Target::Paths(path) => {
                args.push(self.path_flag());
                args.push(path.clone());
            }
            Target::Tests { path, name } => {
                args.push(self.path_flag());
                args.push(path.clone());
                args.push(self.flag("testNamePattern"));
                args.push(name.clone());
            }
            Target::Related(file) => {
                args.push(self.flag("findRelatedTests"));
                args.push(file.clone());
            }
        }
        args
    }

    /// The arguments of a watcher over all tests, with Jest's default
    /// reporter and the plugin's, which announces each cycle.
    pub fn watch_args(
        &self,
        report: &str,
        coverage: bool,
        watch: Watch,
        reporter: &str,
    ) -> Vec<String> {
        let mut args = self.run_args(&Target::All, report, coverage, false, watch);
        self.add_reporter(&mut args, reporter);
        args
    }

    /// Adds Jest's default reporter and the plugin's, which names each test
    /// file as Jest starts it.
    pub fn add_reporter(&self, args: &mut Vec<String>, reporter: &str) {
        for name in ["default", reporter] {
            args.push(self.flag("reporters"));
            args.push(name.to_owned());
        }
    }

    /// The arguments that list the test files into `report`.
    pub fn list_args(&self, report: &str) -> Vec<String> {
        let mut args = self.args.clone();
        args.push(self.flag("listTests"));
        args.push(self.flag("json"));
        args.push(self.flag("outputFile"));
        args.push(report.to_owned());
        args.push(format!("{}=false", self.flag("watchAll")));
        args
    }
}

fn join(root: &str, path: &str) -> String {
    if root == "." {
        path.to_owned()
    } else {
        format!("{root}/{path}")
    }
}

/// A path as a regular expression matching it literally: every ASCII
/// character but letters and digits gets a backslash.
pub fn escape_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len() * 2);
    for c in path.chars() {
        if c.is_ascii() && !c.is_ascii_alphanumeric() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A test name as a regular expression matching it literally.
pub fn escape_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len() * 2);
    for c in name.chars() {
        if "\\^$.|?*+()[]{}/".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The `--testNamePattern` for a test's full name, or a describe block's,
/// which also matches every test inside it.
pub fn name_pattern(full_name: &str, is_test: bool) -> String {
    if is_test {
        format!("^{}$", escape_name(full_name))
    } else {
        format!("^{}( |$)", escape_name(full_name))
    }
}

/// The `--testPathPattern` for one file, or a folder with its subfolders.
pub fn path_pattern(absolute: &str, is_file: bool) -> String {
    if is_file {
        format!("{}$", escape_path(absolute))
    } else {
        format!("{}/", escape_path(absolute))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines() {
        let cli = Cli::new("", ".", true, false, false).unwrap();
        assert_eq!(cli.program, "node_modules/.bin/jest");
        let cli = Cli::new("", "packages/app", false, false, false).unwrap();
        assert_eq!(
            (cli.program.as_str(), cli.args.clone()),
            ("npx", vec!["--no-install".into(), "jest".into()])
        );
        let cli = Cli::new("npm test --", "packages/app", true, false, false).unwrap();
        assert_eq!(
            (cli.program.as_str(), cli.args.clone()),
            ("npm", vec!["test".into(), "--".into()])
        );
        let cli = Cli::new(
            "./node_modules/.bin/jest --config 'my config.js'",
            "app",
            true,
            false,
            false,
        )
        .unwrap();
        assert_eq!(cli.program, "app/node_modules/.bin/jest");
        assert_eq!(cli.args, vec!["--config", "my config.js"]);
        assert!(
            Cli::new("jest 'open", ".", true, false, false)
                .unwrap_err()
                .contains("can't be read")
        );
    }

    #[test]
    fn dashed_and_jest30_flags() {
        let cli = Cli::new("jest", ".", true, true, true).unwrap();
        let args = cli.run_args(
            &Target::Tests {
                path: "a".into(),
                name: "b".into(),
            },
            "r.json",
            true,
            true,
            Watch::No,
        );
        assert_eq!(
            args,
            vec![
                "--test-location-in-results",
                "--json",
                "--use-stderr",
                "--output-file",
                "r.json",
                "--watch-all=false",
                "--coverage",
                "--update-snapshot",
                "--test-path-patterns",
                "a",
                "--test-name-pattern",
                "b",
            ]
        );
        let cli = Cli::new("jest", ".", true, false, false).unwrap();
        let args = cli.run_args(
            &Target::Related("/p/src/sum.js".into()),
            "r.json",
            false,
            false,
            Watch::All,
        );
        assert_eq!(
            &args[4..],
            [
                "r.json",
                "--watchAll",
                "--findRelatedTests",
                "/p/src/sum.js"
            ]
        );
        assert_eq!(
            cli.list_args("l.json"),
            vec![
                "--listTests",
                "--json",
                "--outputFile",
                "l.json",
                "--watchAll=false"
            ]
        );
    }

    #[test]
    fn watchers_and_related_runs_add_the_plugins_reporter() {
        let cli = Cli::new("jest", ".", true, false, false).unwrap();
        let args = cli.watch_args("w.json", true, Watch::Changed, "/s/r.cjs");
        assert_eq!(
            &args[4..],
            [
                "w.json",
                "--watch",
                "--coverage",
                "--reporters",
                "default",
                "--reporters",
                "/s/r.cjs"
            ]
        );
        let mut args = cli.run_args(
            &Target::Related("/p/src/sum.js".into()),
            "r.json",
            false,
            false,
            Watch::No,
        );
        cli.add_reporter(&mut args, "/s/r.cjs");
        assert_eq!(
            &args[4..],
            [
                "r.json",
                "--watchAll=false",
                "--findRelatedTests",
                "/p/src/sum.js",
                "--reporters",
                "default",
                "--reporters",
                "/s/r.cjs",
            ]
        );
    }

    #[test]
    fn patterns_escape() {
        assert_eq!(
            path_pattern("/p/src/a.test.js", true),
            "\\/p\\/src\\/a\\.test\\.js$"
        );
        assert_eq!(path_pattern("/p/my_src", false), "\\/p\\/my\\_src/");
        assert_eq!(
            name_pattern("sum adds (1+1)", true),
            "^sum adds \\(1\\+1\\)$"
        );
        assert_eq!(name_pattern("sum", false), "^sum( |$)");
    }
}
