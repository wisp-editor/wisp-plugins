//! The WIT versions this crate was built from, read from `wit/` at compile
//! time, so no version is spelled in code.

/// Each `wisp:*` package and its WIT file under `wit/`.
macro_rules! api {
    ($($file:literal),+ $(,)?) => {
        /// The `wisp:*` packages of the WIT this SDK was built from, each
        /// with its version, as `("ui", "1.0.0")`. A component built with
        /// this SDK imports and exports these versions.
        pub const API: &[(&str, &str)] = &[$(package(include_str!(concat!("../wit/", $file)))),+];
    };
}

api! {
    "deps/types.wit",
    "plugin.wit",
    "deps/shared.wit",
    "deps/visual.wit",
    "deps/interop.wit",
    "deps/network.wit",
    "deps/runtime.wit",
    "deps/workspace.wit",
    "deps/process.wit",
    "deps/debug.wit",
    "deps/testing.wit",
    "deps/commands.wit",
    "deps/settings.wit",
    "deps/storage.wit",
    "deps/ui.wit",
    "deps/language.wit",
    "deps/view.wit",
    "deps/terminal.wit",
}

/// The name and version of the first line of `text` that starts with
/// `package wisp:`, as in `package wisp:ui@1.0.0;`. A file without one
/// fails the build.
const fn package(text: &'static str) -> (&'static str, &'static str) {
    const PACKAGE: &[u8] = b"package wisp:";
    let bytes = text.as_bytes();
    let mut start = 0;
    'lines: loop {
        if start + PACKAGE.len() > bytes.len() {
            panic!("a WIT file has no `package wisp:` line");
        }
        if start == 0 || bytes[start - 1] == b'\n' {
            let mut i = 0;
            while i < PACKAGE.len() {
                if bytes[start + i] != PACKAGE[i] {
                    start += 1;
                    continue 'lines;
                }
                i += 1;
            }
            break;
        }
        start += 1;
    }
    let name = start + PACKAGE.len();
    let at = find(bytes, name, b'@');
    let end = find(bytes, at + 1, b';');
    (slice(text, name, at), slice(text, at + 1, end))
}

/// The index of `byte` from `from` on, within the line.
const fn find(bytes: &[u8], from: usize, byte: u8) -> usize {
    let mut i = from;
    while i < bytes.len() && bytes[i] != b'\n' {
        if bytes[i] == byte {
            return i;
        }
        i += 1;
    }
    panic!("a WIT file's `package` line isn't `package wisp:<name>@<version>;`");
}

const fn slice(text: &'static str, start: usize, end: usize) -> &'static str {
    let (head, _) = text.as_bytes().split_at(end);
    let (_, part) = head.split_at(start);
    match core::str::from_utf8(part) {
        Ok(part) => part,
        Err(_) => panic!("a WIT file's `package` line isn't UTF-8"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_line_is_read_after_its_docs() {
        let text = "/// Mentions `package wisp:other@9.9.9;`.\n\
                    package wisp:sample@1.20.3;\n\
                    interface host {}\n";
        assert_eq!(package(text), ("sample", "1.20.3"));
    }

    #[test]
    fn api_lists_every_wit_file() {
        let wit = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("wit");
        let mut files = vec![wit.join("plugin.wit")];
        for entry in std::fs::read_dir(wit.join("deps")).unwrap() {
            files.push(entry.unwrap().path());
        }
        let mut found: Vec<(String, String)> = files
            .iter()
            .map(|path| {
                let text = std::fs::read_to_string(path).unwrap();
                let (name, version) = package(Box::leak(text.into_boxed_str()));
                (name.to_owned(), version.to_owned())
            })
            .collect();
        found.sort();
        let mut api: Vec<(String, String)> = API
            .iter()
            .map(|(name, version)| (name.to_string(), version.to_string()))
            .collect();
        api.sort();
        assert_eq!(found, api);
    }
}
