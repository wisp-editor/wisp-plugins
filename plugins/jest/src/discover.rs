//! Finds `describe`, `it` and `test` blocks in a test file with a syntax
//! query, and nests them by where they sit.

/// Matches test blocks (pattern 0) and snapshot matchers (pattern 1).
pub const QUERY: &str = r#"
(call_expression
  function: [(identifier) (member_expression) (call_expression)] @fn
  arguments: (arguments . (_) @name)
  (#match? @fn "^[fx]?(describe|it|test)([.(`]|$)")) @call

(call_expression
  function: (member_expression
    property: (property_identifier) @snap)
  (#match? @snap "^(toMatchSnapshot|toMatchInlineSnapshot|toThrowErrorMatchingSnapshot|toThrowErrorMatchingInlineSnapshot)$"))
"#;

/// A place in a file, 0-based.
pub type At = (u32, u32);

/// One call the query found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    /// The called expression's text, such as `test.each([...])` or `it`.
    pub callee: String,
    /// The first argument's text, such as `'adds'`.
    pub name: String,
    pub start: At,
    pub end: At,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Describe,
    Test,
}

/// A `describe` or a test, with what it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    /// The name when the source spells it out; none for names built at
    /// run time, such as `test.each` or a template with `${}`.
    pub name: Option<String>,
    /// What the row shows: the name, or the source text of a dynamic one.
    pub label: String,
    pub start: At,
    pub end: At,
    /// Whether a snapshot matcher is called in it.
    pub snapshot: bool,
    pub children: Vec<Block>,
}

/// What a callee is: a block kind and whether its name is dynamic (each).
/// None for calls that aren't blocks, such as the inner `test.each(table)`.
pub fn classify(callee: &str) -> Option<(Kind, bool)> {
    let cut = callee.find(['(', '`']).unwrap_or(callee.len());
    let (head, rest) = callee.split_at(cut);
    let mut words = head.split('.').map(str::trim);
    let kind = match words.next()? {
        "describe" | "fdescribe" | "xdescribe" => Kind::Describe,
        "it" | "fit" | "xit" | "test" | "xtest" => Kind::Test,
        _ => return None,
    };
    let modifiers: Vec<&str> = words.collect();
    let known = ["only", "skip", "each", "concurrent", "todo", "failing"];
    if modifiers.iter().any(|m| !known.contains(m)) {
        return None;
    }
    let each = modifiers.contains(&"each");
    // `test.each(table)` alone is the inner call; the block is the call
    // of its result, whose callee carries the table.
    if each != !rest.is_empty() {
        return None;
    }
    Some((kind, each))
}

/// The value of a string literal or a template without `${}`, or none for
/// anything else, such as a concatenation or a variable.
pub fn literal(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let quote = chars.next()?;
    if !matches!(quote, '\'' | '"' | '`') {
        return None;
    }
    let mut out = String::new();
    let mut closed = false;
    while let Some(c) = chars.next() {
        if closed {
            return None;
        }
        match c {
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '\n' => {}
                other => out.push(other),
            },
            '$' if quote == '`' && chars.clone().next() == Some('{') => return None,
            c if c == quote => closed = true,
            c => out.push(c),
        }
    }
    closed.then_some(out)
}

/// Nests the calls into blocks by their ranges, and marks tests holding a
/// snapshot matcher at one of `snapshots`.
pub fn build(mut calls: Vec<Call>, snapshots: &[At]) -> Vec<Block> {
    calls.sort_by_key(|c| (c.start, std::cmp::Reverse(c.end)));
    let mut flat: Vec<(Option<usize>, Block)> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for call in calls {
        let Some((kind, each)) = classify(&call.callee) else {
            continue;
        };
        let name = if each {
            None
        } else {
            literal(call.name.trim())
        };
        let label = name
            .clone()
            .unwrap_or_else(|| strip_quotes(call.name.trim()));
        while let Some(&top) = stack.last() {
            if flat[top].1.end >= call.end {
                break;
            }
            stack.pop();
        }
        let parent = stack.last().copied();
        flat.push((
            parent,
            Block {
                kind,
                name,
                label,
                start: call.start,
                end: call.end,
                snapshot: false,
                children: Vec::new(),
            },
        ));
        stack.push(flat.len() - 1);
    }
    for &at in snapshots {
        if let Some(index) = flat
            .iter()
            .rposition(|(_, b)| b.kind == Kind::Test && b.start <= at && at <= b.end)
        {
            flat[index].1.snapshot = true;
        }
    }
    // Children come after their parents, so attach from the end.
    let mut roots = Vec::new();
    let mut nodes: Vec<Option<Block>> = Vec::with_capacity(flat.len());
    let parents: Vec<Option<usize>> = flat.iter().map(|(p, _)| *p).collect();
    nodes.extend(flat.into_iter().map(|(_, b)| Some(b)));
    for index in (0..nodes.len()).rev() {
        let block = nodes[index].take().expect("each block is taken once");
        match parents[index] {
            Some(parent) => nodes[parent]
                .as_mut()
                .expect("parents come first")
                .children
                .insert(0, block),
            None => roots.insert(0, block),
        }
    }
    roots
}

fn strip_quotes(text: &str) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = flat.trim_matches(|c| c == '\'' || c == '"' || c == '`');
    if trimmed.chars().count() > 80 {
        let cut: String = trimmed.chars().take(79).collect();
        format!("{cut}…")
    } else {
        trimmed.to_owned()
    }
}

/// Runs the query over a file and builds its blocks.
pub fn parse_file(path: &str) -> wisp_sdk::Result<Vec<Block>> {
    let mut calls = Vec::new();
    let mut snapshots = Vec::new();
    for found in wisp_sdk::workspace::query(path, QUERY)? {
        if found.pattern == 1 {
            if let Some(snap) = found.capture("snap") {
                snapshots.push((snap.range.start.line, snap.range.start.column));
            }
            continue;
        }
        let (Some(callee), Some(name), Some(call)) = (
            found.capture("fn"),
            found.capture("name"),
            found.capture("call"),
        ) else {
            continue;
        };
        calls.push(Call {
            callee: callee.text.clone(),
            name: name.text.clone(),
            start: (call.range.start.line, call.range.start.column),
            end: (call.range.end.line, call.range.end.column),
        });
    }
    Ok(build(calls, &snapshots))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(callee: &str, name: &str, start: u32, end: u32) -> Call {
        Call {
            callee: callee.into(),
            name: name.into(),
            start: (start, 0),
            end: (end, 2),
        }
    }

    #[test]
    fn classifies_callees() {
        assert_eq!(classify("it"), Some((Kind::Test, false)));
        assert_eq!(classify("describe.skip"), Some((Kind::Describe, false)));
        assert_eq!(classify("test.concurrent.only"), Some((Kind::Test, false)));
        assert_eq!(classify("test.each([\n [1]\n])"), Some((Kind::Test, true)));
        assert_eq!(
            classify("describe.each`a | b`"),
            Some((Kind::Describe, true))
        );
        assert_eq!(classify("test.each"), None);
        assert_eq!(classify("testing"), None);
        assert_eq!(classify("test.foo"), None);
    }

    #[test]
    fn literals() {
        assert_eq!(literal("'adds'"), Some("adds".into()));
        assert_eq!(literal(r#""it's \"ok\"""#), Some("it's \"ok\"".into()));
        assert_eq!(literal("`plain`"), Some("plain".into()));
        assert_eq!(literal("`template ${1 + 1}`"), None);
        assert_eq!(literal("'a' + 'b'"), None);
        assert_eq!(literal("name"), None);
    }

    #[test]
    fn nests_blocks_and_marks_snapshots() {
        let blocks = build(
            vec![
                call("test", "'top level'", 20, 23),
                call("describe", "'sum'", 2, 18),
                call("it", "'adds'", 3, 5),
                call("test.each([[1]])", "'adds %i'", 7, 9),
                call("test", "`t ${x}`", 11, 13),
                call("expect", "x", 4, 4),
            ],
            &[(21, 20)],
        );
        assert_eq!(blocks.len(), 2);
        let sum = &blocks[0];
        assert_eq!(sum.name.as_deref(), Some("sum"));
        let labels: Vec<_> = sum
            .children
            .iter()
            .map(|b| (b.label.as_str(), b.name.is_some()))
            .collect();
        assert_eq!(
            labels,
            vec![("adds", true), ("adds %i", false), ("t ${x}", false)]
        );
        assert!(blocks[1].snapshot);
        assert!(!sum.children[0].snapshot);
    }
}
