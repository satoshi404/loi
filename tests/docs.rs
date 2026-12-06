use std::fs;
use std::path::Path;

/// Split a Markdown table row on unescaped `|` characters.
fn split_row(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if chars.peek() == Some(&'|') => {
                current.push('|');
                chars.next();
            }
            '|' => {
                cells.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    cells.push(current.trim().to_string());
    cells
}

fn links_in(text: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("](") {
        let after = &rest[start + 2..];
        let Some(end) = after.find(')') else {
            break;
        };
        links.push(after[..end].to_string());
        rest = &after[end + 1..];
    }
    links
}

fn check_link(line: usize, link: &str, failures: &mut Vec<String>) {
    if link.starts_with("http://") || link.starts_with("https://") {
        return;
    }
    let (path, anchor) = match link.split_once('#') {
        Some((path, anchor)) => (path, Some(anchor)),
        None => (link, None),
    };
    let full = Path::new("development").join(path);
    let Ok(contents) = fs::read_to_string(&full) else {
        failures.push(format!(
            "line {line}: link points to missing file {}",
            full.display()
        ));
        return;
    };
    if let Some(anchor) = anchor {
        let marker = format!("<a id=\"{anchor}\"></a>");
        if !contents.contains(&marker) {
            failures.push(format!(
                "line {line}: link anchor '{anchor}' missing in {}",
                full.display()
            ));
        }
    }
}

fn decision_rows() -> Vec<(usize, Vec<String>)> {
    let text = fs::read_to_string("development/DECISIONS.md").expect("read DECISIONS.md");
    text.lines()
        .enumerate()
        .filter(|(_, line)| line.trim_start().starts_with("| 20"))
        .map(|(index, line)| (index + 1, split_row(line)))
        .collect()
}

#[test]
fn decisions_are_one_line_with_status_and_details_link() {
    let rows = decision_rows();
    assert!(!rows.is_empty(), "no decision rows found");

    let mut failures = Vec::new();
    for (line, cells) in &rows {
        if cells.len() != 4 {
            failures.push(format!(
                "line {line}: expected 4 columns, found {} ({cells:?})",
                cells.len()
            ));
            continue;
        }
        let decision = &cells[1];
        let status = &cells[2];
        let details = &cells[3];

        if decision.chars().count() > 200 {
            failures.push(format!(
                "line {line}: decision is {} chars (max 200)",
                decision.chars().count()
            ));
        }
        if !(status.starts_with("Active") || status.starts_with("Superseded by [")) {
            failures.push(format!("line {line}: unexpected status {status:?}"));
        }
        let link = details
            .strip_prefix("[details](")
            .and_then(|rest| rest.strip_suffix(')'))
            .unwrap_or("");
        if link.is_empty() {
            failures.push(format!("line {line}: missing [details](...) link"));
            continue;
        }
        check_link(*line, link, &mut failures);
        for status_link in links_in(status) {
            check_link(*line, &status_link, &mut failures);
        }
    }

    assert!(
        failures.is_empty(),
        "DECISIONS.md invariants failed:\n{}",
        failures.join("\n")
    );
}
