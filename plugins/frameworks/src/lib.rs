//! Shared command implementations. Each pack compiles its own definition and
//! can be approved, disabled and upgraded independently.
mod navigation;
mod project;

use project::Package;
use serde_json::json;
use std::{marker::PhantomData, path::Path};
use wisp_sdk::{Activation, Plugin, Result, commands::Invocation, debug, terminal, ui, workspace};

pub trait Definition: 'static {
    const NAME: &'static str;
    /// At least one direct dependency must identify this family.
    const DEPENDENCIES: &'static [&'static str];
    const EXCLUDE: &'static [&'static str] = &[];
    /// Most specific patterns first. A file has a single entry in the picker.
    const FILES: &'static [(&'static str, &'static str)];
    /// Directory served relative to an absolute source map root.
    const SOURCE_MAP_DIRECTORY: Option<&'static str> = None;
    /// URL path and corresponding client directory, when served below a prefix.
    fn client_mount(_package: &Path) -> Option<(&'static str, std::path::PathBuf)> {
        None
    }
    /// A tree-sitter query for named locations in the active editor.
    fn section_query(_file: &Path) -> Option<&'static str> {
        None
    }
}

/// Only top-level blocks count. A nested template or commented tag is
/// not another section of the component.
pub fn vue_sections(file: &Path) -> Option<&'static str> {
    (file.extension()? == "vue").then_some(
        r#"
        (document (_ [
            (start_tag (tag_name) @tag)
            (self_closing_tag (tag_name) @tag)
        ])
            (#match? @tag "^(template|script|style)$"))
    "#,
    )
}

/// Points are in the author's source, before the optimizer extracts lazy chunks.
pub fn qwik_sections(file: &Path) -> Option<&'static str> {
    let ext = file.extension()?.to_str()?;
    matches!(ext, "tsx" | "jsx").then_some(
        r#"
        (jsx_attribute (property_identifier) @section
            (#match? @section "^on[A-Z].*[$]$"))
        (variable_declarator
            name: (identifier) @section
            value: (call_expression function: (identifier) @factory)
            (#match? @factory "^(routeLoader|component)[$]$"))
    "#,
    )
}

pub struct Framework<D>(PhantomData<D>);

impl<D: Definition> Plugin for Framework<D> {
    fn activate(_: Activation) -> Result<Self> {
        Ok(Self(PhantomData))
    }
    fn command(&mut self, command: &str, _: Invocation) -> Result<()> {
        let command = command.to_owned();
        let editor = workspace::active_editor()?.ok_or("Open a project file first.")?;
        let trust = workspace::trust();
        wisp_sdk::spawn(async move {
            let file = Path::new(&editor.path);
            let package = Package::resolve::<D>(file).await?;
            if !trust.is_current() || !trust.is_trusted() {
                return Err("The project's trust changed.".into());
            }
            match command.as_str() {
                "navigate" | "tests" => {
                    navigation::choose::<D>(&package, file, command == "tests", trust).await
                }
                "dev" | "build" | "test" => {
                    let script = package.script(&command)?;
                    let title = format!("{} · {script}", D::NAME);
                    let options = terminal::Options::new(&package.manager, title)
                        .args(["run", script])
                        .cwd(&package.dir);
                    terminal::open(&options)?.detach();
                    Ok(())
                }
                "debug" => {
                    let script = package.script("dev")?;
                    let choices = ["chrome", "edge", "firefox"];
                    let items = ["Chrome", "Edge", "Firefox"].map(|browser| {
                        ui::PickItem::new(browser).description(format!(
                            "{} run {script} · {}",
                            package.manager,
                            package.dir.display()
                        ))
                    });
                    let Some(selected) = ui::quick_pick(
                        &items,
                        &ui::PickOptions::new().title("Debug the dev server and browser"),
                    )
                    .await
                    else {
                        return Ok(());
                    };
                    let Some(browser) = selected.first().and_then(|i| choices.get(*i)) else {
                        return Ok(());
                    };
                    package.recheck::<D>(file, trust).await?;
                    let mut config = json!({"request":"launch","cwd":package.dir,"webRoot":package.dir,"browser":browser,"server":{"manager":package.manager,"script":script}});
                    if let Some(folder) = D::SOURCE_MAP_DIRECTORY {
                        config["sourceMapDirectory"] = json!(folder);
                    }
                    if let Some((prefix, dir)) = D::client_mount(&package.dir) {
                        config["webPrefix"] = json!(prefix);
                        config["webRoot"] = json!(dir);
                    }
                    debug::start(&format!("{} · {browser}", D::NAME), "web-debug", &config)?
                        .detach();
                    Ok(())
                }
                _ => Err("Unknown framework command.".into()),
            }
        });
        Ok(())
    }
}

/// Exercise the same detection, command selection and navigation used by
/// the component, against a real project under fixtures/js-ts.
#[doc(hidden)]
pub fn check_fixture<D: Definition>(folder: &Path, expected: &[(&str, &str)]) {
    let package = Package::load::<D>(folder.to_owned(), "pnpm".into()).unwrap();
    package.script("dev").unwrap();
    package.script("build").unwrap();
    let results = navigation::files::<D>(folder, false).unwrap();
    for &(label, path) in expected {
        assert!(
            results
                .iter()
                .any(|(kind, p)| kind == &label && *p == folder.join(path)),
            "missing {label} {path}"
        );
    }
}

#[cfg(test)]
mod tests;
