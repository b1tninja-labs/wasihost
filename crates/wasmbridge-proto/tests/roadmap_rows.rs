//! The obligation matrix in `ROADMAP.md` is checked against the test suite.

use std::collections::BTreeSet;
use std::path::Path;

/// The attribute lines directly above `fn name(`, or `None` when the source has no such function.
fn attributes<'a>(source: &'a str, name: &str) -> Option<Vec<&'a str>> {
    let lines: Vec<&str> = source.lines().collect();
    let needle = format!("fn {name}(");
    let at = lines.iter().position(|l| l.starts_with(&needle))?;
    Some(
        lines[..at]
            .iter()
            .rev()
            .take_while(|l| l.starts_with("#["))
            .copied()
            .collect(),
    )
}

#[test]
fn roadmap_rows_match_the_tests() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read =
        |p: &str| std::fs::read_to_string(root.join(p)).unwrap_or_else(|e| panic!("{p}: {e}"));
    let mut named = BTreeSet::new();
    for line in read("ROADMAP.md").lines().filter(|l| l.starts_with("| [")) {
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        assert_eq!(cells.len(), 4, "a row has four cells: {line}");
        assert!(["[open]", "[ok]"].contains(&cells[0]), "status: {line}");
        let (path, name) = cells[3]
            .trim_matches('`')
            .split_once("::")
            .unwrap_or_else(|| panic!("no test named: {line}"));
        let source = read(path);
        let attrs = attributes(&source, name).unwrap_or_else(|| panic!("{path} has no fn {name}"));
        assert!(attrs.contains(&"#[test]"), "{path}::{name} is not a test");
        let ignored = attrs.iter().any(|a| a.starts_with("#[ignore"));
        assert_eq!(
            ignored,
            cells[0] == "[open]",
            "{path}::{name} disagrees with its status"
        );
        assert!(
            named.insert(format!("{path}::{name}")),
            "{name} is named twice"
        );
    }
    assert!(!named.is_empty(), "no rows were read");

    for krate in ["wasmbridge-proto", "wasmbridge-host", "wasmbridge-client"] {
        let path = format!("crates/{krate}/tests/roadmap_stubs.rs");
        for name in read(&path)
            .lines()
            .filter_map(|l| l.strip_prefix("fn "))
            .filter_map(|l| l.split('(').next())
        {
            let full = format!("{path}::{name}");
            assert!(named.contains(&full), "{full} has no row");
        }
    }
}
