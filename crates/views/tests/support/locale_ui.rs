// omit the independently tested language controls and password visibility button
pub fn normalize_locale_ui(lines: Vec<String>) -> Vec<String> {
    let mut result = Vec::with_capacity(lines.len());
    let mut cursor = 0;
    while let Some(line) = lines.get(cursor) {
        let control = if starts_tag(line, "details") {
            closing_tag(&lines, cursor, "details").filter(|end| {
                line.contains(" data-ui-language-picker=")
                    || lines[cursor + 1..*end]
                        .iter()
                        .any(|child| starts_tag(child, "div") && child.contains(" class=\"language-list-menu shadow\""))
            })
        } else if starts_tag(line, "button") && (line.contains(" data-password-toggle=") || line.contains(" data-password-toggle>")) {
            closing_tag(&lines, cursor, "button")
        } else if starts_tag(line, "script") && is_digested_asset(line, "web_locale", ".js") && line.contains(" type=\"module\"") {
            closing_tag(&lines, cursor, "script")
        } else {
            None
        };
        if let Some(end) = control {
            cursor = end + 1;
            continue;
        }

        if starts_tag(line, "img")
            && is_digested_asset(line, "password", ".svg")
            && lines[..cursor].iter().rev().take_while(|line| line.as_str() != "</label>").any(|line| {
                starts_tag(line, "input")
                    && (line.contains(" autocomplete=\"current-password\"") || line.contains(" autocomplete=\"new-password\""))
                    && (line.contains(" name=\"password\"") || line.contains(" name=\"user[password]\""))
            })
        {
            cursor += 1;
            continue;
        }
        let line = match line.as_str() {
            "<html lang=\"en\">" | "<html lang=\"ru\">" => "<html>".to_string(),
            _ => line.clone(),
        };
        if !matches!(line.as_str(), "\" \"" | "# ") || result.last() != Some(&line) {
            result.push(line);
        }
        cursor += 1;
    }
    result
}

fn is_digested_asset(line: &str, stem: &str, suffix: &str) -> bool {
    line.split_once(" src=\"/assets/")
        .and_then(|(_, value)| value.split_once('"').map(|(path, _)| path))
        .and_then(|path| path.strip_prefix(stem)?.strip_prefix('-')?.strip_suffix(suffix))
        .is_some_and(|digest| (7..=64).contains(&digest.len()) && digest.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
}

fn starts_tag(line: &str, name: &str) -> bool {
    line.strip_prefix('<').and_then(|line| line.strip_prefix(name)).is_some_and(|rest| rest.starts_with([' ', '>']))
}

fn closing_tag(lines: &[String], start: usize, name: &str) -> Option<usize> {
    let closing = format!("</{name}>");
    let mut depth = 1;
    for (index, line) in lines.iter().enumerate().skip(start + 1) {
        if starts_tag(line, name) {
            depth += 1;
        } else if *line == closing {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}
