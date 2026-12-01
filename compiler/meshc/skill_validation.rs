use std::collections::{HashMap, HashSet};

pub fn parse_frontmatter(index: &str) -> &str {
    let first_end = index.find('\n').unwrap_or(index.len());
    let first_line = index[..first_end].trim_end_matches('\r');
    assert_eq!(
        first_line, "---",
        "SKILL.md must start with YAML frontmatter"
    );
    let mut offset = if first_end < index.len() {
        first_end + 1
    } else {
        index.len()
    };

    let mut seen_keys = HashSet::new();
    let mut current_key: Option<&str> = None;
    let mut name_value: Option<String> = None;
    let mut desc_indicator: Option<String> = None;
    let mut desc_lines: Vec<String> = Vec::new();

    while offset < index.len() {
        let next_nl = index[offset..].find('\n').map(|n| offset + n);
        let line_end = next_nl.unwrap_or(index.len());
        let raw_line = index[offset..line_end].trim_end_matches('\r');
        offset = next_nl.map_or(index.len(), |nl| nl + 1);

        if raw_line == "---" {
            assert_eq!(
                name_value.as_deref(),
                Some("mesh"),
                "SKILL.md frontmatter must set 'name: mesh'"
            );
            let description = desc_indicator
                .as_deref()
                .map(unquote_yaml_scalar)
                .filter(|s| !is_empty_or_yaml_null(s))
                .or_else(|| {
                    let joined = desc_lines.join(" ");
                    let trimmed = joined.trim();
                    (!is_empty_or_yaml_null(trimmed)).then(|| trimmed.to_owned())
                });
            assert!(
                description.is_some(),
                "SKILL.md frontmatter missing non-empty description"
            );
            return &index[offset..];
        }

        assert!(
            !raw_line.trim().is_empty(),
            "SKILL.md frontmatter must close with '---' before body content"
        );

        if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
            match current_key {
                Some("description") => desc_lines.push(raw_line.trim().to_owned()),
                Some("name") => panic!("SKILL.md frontmatter 'name' must be a single line"),
                Some(_) => {}
                None => panic!("unexpected indented line in SKILL.md frontmatter: {raw_line}"),
            }
            continue;
        }

        let Some((key, value)) = raw_line.split_once(':') else {
            panic!("invalid line in SKILL.md frontmatter: {raw_line}");
        };
        assert!(
            !key.is_empty()
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "invalid frontmatter key in SKILL.md: {raw_line}"
        );
        assert!(
            seen_keys.insert(key),
            "duplicate frontmatter key '{key}' in SKILL.md"
        );
        current_key = Some(key);
        let trimmed = strip_unquoted_yaml_comment(value.trim());
        match key {
            "name" => {
                name_value = Some(unquote_yaml_scalar(trimmed));
            }
            "description" => {
                if !matches!(trimmed, "" | "|" | ">" | "|-" | ">-" | "|+" | ">+") {
                    desc_indicator = Some(trimmed.to_owned());
                }
            }
            _ => {}
        }
    }
    panic!("missing closing frontmatter delimiter in SKILL.md");
}

fn strip_unquoted_yaml_comment(raw: &str) -> &str {
    if raw.starts_with('"') || raw.starts_with('\'') {
        return raw;
    }
    if raw.starts_with('#') {
        return "";
    }
    for (idx, ch) in raw.char_indices() {
        if ch == '#' && raw[..idx].ends_with(|c: char| c.is_ascii_whitespace()) {
            return raw[..idx].trim_end();
        }
    }
    raw
}

fn is_empty_or_yaml_null(value: &str) -> bool {
    value.is_empty() || matches!(value, "~" | "null" | "Null" | "NULL")
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].trim().to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn strip_code_and_html_comments(body: &str) -> String {
    let mut without_code_blocks = String::with_capacity(body.len());
    let mut active_fence: Option<(u8, usize)> = None;
    let mut prev_blank = true;
    let mut in_indented_code = false;
    for line in body.lines() {
        let trimmed_indent = line.trim_start_matches(' ');
        let indent = line.len() - trimmed_indent.len();
        if let Some((fence_char, fence_len)) = active_fence {
            if indent <= 3 {
                let run = trimmed_indent
                    .bytes()
                    .take_while(|&b| b == fence_char)
                    .count();
                if run >= fence_len && trimmed_indent[run..].trim().is_empty() {
                    active_fence = None;
                }
            }
            continue;
        }
        if line.trim().is_empty() {
            prev_blank = true;
            without_code_blocks.push('\n');
            continue;
        }
        let is_indented = indent >= 4 || line.starts_with('\t');
        if is_indented && (prev_blank || in_indented_code) {
            in_indented_code = true;
            prev_blank = false;
            continue;
        }
        in_indented_code = false;
        prev_blank = false;
        if indent <= 3 {
            let first = trimmed_indent.as_bytes().first().copied();
            if matches!(first, Some(b'`' | b'~')) {
                let fence_char = first.unwrap();
                let run = trimmed_indent
                    .bytes()
                    .take_while(|&b| b == fence_char)
                    .count();
                let info = &trimmed_indent[run..];
                if run >= 3 && (fence_char == b'~' || !info.contains('`')) {
                    active_fence = Some((fence_char, run));
                    continue;
                }
            }
        }
        without_code_blocks.push_str(line);
        without_code_blocks.push('\n');
    }

    let bytes = without_code_blocks.as_bytes();
    let mut stripped = String::with_capacity(without_code_blocks.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_punctuation() {
            stripped.push(' ');
            i += 2;
            continue;
        }
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            let mut j = i + run;
            let mut closed = None;
            while j < bytes.len() {
                if bytes[j] == b'`' {
                    let close_run = bytes[j..].iter().take_while(|&&b| b == b'`').count();
                    if close_run == run {
                        closed = Some(j + close_run);
                        break;
                    }
                    j += close_run;
                } else {
                    j += 1;
                }
            }
            if let Some(end) = closed {
                stripped.push(' ');
                i = end;
            } else {
                for _ in 0..run {
                    stripped.push('`');
                }
                i += run;
            }
            continue;
        }
        if without_code_blocks[i..].starts_with("<!--") {
            if let Some(rel_end) = without_code_blocks[i + 4..].find("-->") {
                stripped.push(' ');
                i += 4 + rel_end + 3;
                continue;
            }
            break;
        }
        let ch = without_code_blocks[i..].chars().next().unwrap();
        stripped.push(ch);
        i += ch.len_utf8();
    }
    stripped
}

fn normalize_ref_label(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn parse_destination_and_title(after_open: &str) -> Option<(&str, usize)> {
    let bytes = after_open.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }

    let target = if bytes[i] == b'<' {
        i += 1;
        let start = i;
        while i < bytes.len() && bytes[i] != b'>' && bytes[i] != b'\n' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'>' {
            return None;
        }
        let dest = &after_open[start..i];
        i += 1;
        dest
    } else {
        let start = i;
        let mut paren_depth = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'(' => {
                    paren_depth += 1;
                    i += 1;
                }
                b')' => {
                    if paren_depth == 0 {
                        break;
                    }
                    paren_depth -= 1;
                    i += 1;
                }
                b if b.is_ascii_whitespace() => break,
                _ => i += 1,
            }
        }
        &after_open[start..i]
    };

    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i < bytes.len() && matches!(bytes[i], b'"' | b'\'' | b'(') {
        let close = if bytes[i] == b'(' { b')' } else { bytes[i] };
        i += 1;
        while i < bytes.len() && bytes[i] != close {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
            } else {
                i += 1;
            }
        }
        if i >= bytes.len() {
            return None;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    if i < bytes.len() && bytes[i] == b')' {
        Some((target, i + 1))
    } else {
        None
    }
}

fn extract_ref_destination(raw: &str) -> Option<&str> {
    let dest_part = raw.trim_start();
    let dest = if let Some(angled) = dest_part.strip_prefix('<') {
        angled.split('>').next()?
    } else {
        dest_part.split_whitespace().next()?
    };
    (!dest.is_empty()).then_some(dest)
}

fn parse_ref_definitions(text: &str) -> (String, HashMap<String, String>) {
    let mut defs = HashMap::new();
    let mut body = String::with_capacity(text.len());
    let lines: Vec<&str> = text.lines().collect();
    let mut idx = 0;
    while idx < lines.len() {
        let line = lines[idx];
        let trimmed_indent = line.trim_start_matches(' ');
        let indent = line.len() - trimmed_indent.len();
        if indent <= 3 {
            if let Some(after_open) = trimmed_indent.strip_prefix('[') {
                if let Some((label, after_colon)) = after_open.split_once("]:") {
                    if !label.trim().is_empty() && !label.contains('[') && !label.contains(']') {
                        if let Some(dest) = extract_ref_destination(after_colon) {
                            defs.entry(normalize_ref_label(label))
                                .or_insert_with(|| dest.to_owned());
                            body.push('\n');
                            idx += 1;
                            continue;
                        }
                        if after_colon.trim().is_empty() && idx + 1 < lines.len() {
                            if let Some(dest) = extract_ref_destination(lines[idx + 1]) {
                                defs.entry(normalize_ref_label(label))
                                    .or_insert_with(|| dest.to_owned());
                                body.push('\n');
                                body.push('\n');
                                idx += 2;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        body.push_str(line);
        body.push('\n');
        idx += 1;
    }
    (body, defs)
}

fn find_matching_bracket(text: &str, open_idx: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < bytes.len() {
        if bytes[i] == b'\n' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            return None;
        }
        match bytes[i] {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn resolve_and_validate_target(
    source_path: &str,
    target: &str,
    files: &[String],
) -> Option<String> {
    if target.is_empty()
        || target.starts_with("http://")
        || target.starts_with("https://")
        || target.starts_with("mailto:")
        || target.starts_with('#')
    {
        return None;
    }
    let file_target = target.split('#').next().unwrap();
    let resolved = if source_path == "SKILL.md" {
        assert!(
            !file_target.starts_with('/') && !file_target.contains(".."),
            "invalid relative link target '{target}' in {source_path}"
        );
        file_target.to_owned()
    } else if file_target == "../SKILL.md" {
        "SKILL.md".to_owned()
    } else {
        assert!(
            !file_target.contains('/'),
            "invalid relative link target '{target}' in {source_path}"
        );
        format!("references/{file_target}")
    };
    assert!(
        files.iter().any(|file| file == &resolved),
        "broken link '{target}' in {source_path}"
    );
    Some(resolved)
}

pub fn validate_markdown_links(source_path: &str, body: &str, files: &[String]) -> HashSet<String> {
    let cleaned = strip_code_and_html_comments(body);
    let (text, defs) = parse_ref_definitions(&cleaned);
    for target in defs.values() {
        resolve_and_validate_target(source_path, target, files);
    }

    let mut resolved_targets = HashSet::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        let Some(close_bracket) = find_matching_bracket(&text, i) else {
            i += 1;
            continue;
        };
        let label = &text[i + 1..close_bracket];
        let next = close_bracket + 1;
        if next < bytes.len() && bytes[next] == b'(' {
            if let Some((target, consumed)) = parse_destination_and_title(&text[next + 1..]) {
                if let Some(resolved) = resolve_and_validate_target(source_path, target, files) {
                    resolved_targets.insert(resolved);
                }
                i = next + 1 + consumed;
                continue;
            }
        } else if next < bytes.len() && bytes[next] == b'[' {
            if let Some(ref_close) = find_matching_bracket(&text, next) {
                let raw_ref = &text[next + 1..ref_close];
                let lookup = if raw_ref.is_empty() { label } else { raw_ref };
                if let Some(target) = defs.get(&normalize_ref_label(lookup)) {
                    if let Some(resolved) = resolve_and_validate_target(source_path, target, files)
                    {
                        resolved_targets.insert(resolved);
                    }
                    i = ref_close + 1;
                    continue;
                }
            }
        } else if let Some(target) = defs.get(&normalize_ref_label(label)) {
            if let Some(resolved) = resolve_and_validate_target(source_path, target, files) {
                resolved_targets.insert(resolved);
            }
            i = next;
            continue;
        }
        i += 1;
    }
    resolved_targets
}
