use super::{Definition, project::Package};
use globset::{GlobBuilder, GlobSetBuilder};
use std::{
    fs,
    path::{Path, PathBuf},
};
use wisp_sdk::{
    Location, Position, Range, Result, ui,
    workspace::{self, Trust},
};

pub(crate) fn files<D: Definition>(
    dir: &Path,
    tests: bool,
) -> Result<Vec<(&'static str, PathBuf)>> {
    let patterns = if tests {
        &[
            ("Test", "**/*.{spec,test}.{js,jsx,ts,tsx,mjs,mts}"),
            ("Test", "**/__tests__/**/*.{js,jsx,ts,tsx}"),
        ] as &[(&str, &str)]
    } else {
        D::FILES
    };
    let mut builder = GlobSetBuilder::new();
    for (_, pattern) in patterns {
        builder.add(
            GlobBuilder::new(pattern)
                .literal_separator(true)
                .build()
                .map_err(|e| e.to_string())?,
        );
    }
    let set = builder.build().map_err(|e| e.to_string())?;
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    let mut count = 0;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            count += 1;
            if count > 20000 {
                return Err("Too many files in this package to list.".into());
            }
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.')
                || matches!(
                    &*name,
                    "node_modules" | "dist" | "coverage" | "build" | "target" | "out"
                )
            {
                continue;
            }
            let path = entry.path();
            let ty = entry.file_type()?;
            if ty.is_dir() {
                if !path.join("package.json").try_exists()? {
                    folders.push(path);
                }
            } else if ty.is_file()
                && let Some(&index) = set.matches(path.strip_prefix(dir).unwrap()).first()
            {
                found.push((patterns[index].0, path));
            }
        }
    }
    found.sort();
    Ok(found)
}

fn sections<D: Definition>(file: &Path) -> Result<Vec<(String, u32, u32)>> {
    let Some(query) = D::section_query(file) else {
        return Ok(vec![]);
    };
    let matches = workspace::query(file, query)?;
    Ok(matches
        .iter()
        .filter_map(|m| {
            let (label, start) = if let Some(tag) = m.capture("tag") {
                (format!("<{}>", tag.text), tag.range.start)
            } else {
                let symbol = m.capture("section")?;
                (symbol.text.clone(), symbol.range.start)
            };
            Some((label, start.line, start.column))
        })
        .collect())
}

pub(crate) async fn choose<D: Definition>(
    package: &Package,
    file: &Path,
    tests: bool,
    trust: Trust,
) -> Result<()> {
    let mut targets = Vec::new();
    let root = wisp_sdk::runtime::project_root().ok_or("Open a project first.")?;
    let active = root.join(file);
    let blocks = if tests {
        vec![]
    } else {
        // A missing grammar or a query limit must not hide the project files.
        sections::<D>(&active).unwrap_or_else(|e| {
            wisp_sdk::warn!("Cannot list component sections: {e}");
            vec![]
        })
    };
    for (name, line, column) in &blocks {
        let label = format!("Line {} · {name}", line + 1);
        let at = Range::point(Position::new(*line, *column));
        targets.push((ui::PickItem::new(label), Location::at(&active, at)));
    }
    for (kind, path) in files::<D>(&package.dir, tests)? {
        let relative = path.strip_prefix(&package.dir).unwrap();
        let description = relative.display().to_string();
        targets.push((
            ui::PickItem::new(format!("{kind} · {description}")),
            Location::file(path),
        ));
    }
    if targets.is_empty() {
        return Err(if tests {
            "No matching test files in this package."
        } else {
            "No matching project files."
        }
        .into());
    }
    let (items, locations): (Vec<_>, Vec<_>) = targets.into_iter().unzip();
    let options = ui::PickOptions::new().title(format!("{} · {}", D::NAME, package.dir.display()));
    let Some(selected) = ui::quick_pick(&items, &options).await else {
        return Ok(());
    };
    let Some(&index) = selected.first() else {
        return Ok(());
    };
    let Some(location) = locations.get(index) else {
        return Ok(());
    };
    package.recheck::<D>(file, trust).await?;
    package
        .recheck::<D>(Path::new(&location.path), trust)
        .await?;
    if let Some(block) = blocks.get(index)
        && !sections::<D>(&active)?.contains(block)
    {
        return Err("Section changed. Choose the command again.".into());
    }
    ui::open(location)
}
