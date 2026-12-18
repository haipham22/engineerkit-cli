use serde_json::Value;

fn root_line_spans(lines: &[&str]) -> Vec<(usize, usize)> {
    let (mut spans, mut depth, mut start) = (Vec::new(), None::<i32>, 0usize);
    for (i, line) in lines.iter().enumerate() {
        if let Some(d) = depth {
            let next = d + (line.matches('{').count() as i32) - (line.matches('}').count() as i32);
            if next <= 0 { spans.push((start, i)); depth = None; } else { depth = Some(next); }
        } else if line.trim().starts_with(":root") && line.contains('{') {
            let d = (line.matches('{').count() as i32) - (line.matches('}').count() as i32);
            start = i;
            if d <= 0 { spans.push((start, i)); } else { depth = Some(d); }
        }
    }
    if depth.is_some() && !lines.is_empty() { spans.push((start, lines.len() - 1)); }
    spans
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").into()
}

fn edit_pairs(tool_name: &str, tool_input: &Value) -> Vec<(String, String)> {
    let pair = |v: &Value| (str_field(v, "old_string"), str_field(v, "new_string"));
    if tool_name == "Edit" {
        return vec![pair(tool_input)];
    }
    tool_input.get("edits").and_then(Value::as_array).map(|arr| arr.iter().map(pair).collect()).unwrap_or_default()
}

/// True when `old` is found on disk entirely inside an existing :root block.
fn old_inside_root(disk_text: &str, disk_lines: &[&str], old: &str) -> bool {
    if old.is_empty() || disk_text.is_empty() {
        return false;
    }
    let Some(idx) = disk_text.find(old) else { return false };
    let s_line = disk_text[..idx].matches('\n').count();
    let e_line = s_line + old.matches('\n').count();
    root_line_spans(disk_lines).into_iter().any(|(a, b)| a <= s_line && e_line <= b)
}

pub(super) fn color_spans_exempt(tool_name: &str, tool_input: &Value, disk_text: &str) -> Vec<(usize, usize)> {
    if tool_name == "Write" {
        let content = tool_input.get("content").and_then(Value::as_str).unwrap_or("");
        let lines: Vec<&str> = content.lines().collect();
        return root_line_spans(&lines);
    }
    let mut spans = Vec::new();
    let disk_lines: Vec<&str> = disk_text.lines().collect();
    for (old, new_s) in edit_pairs(tool_name, tool_input) {
        let nl: Vec<&str> = new_s.lines().collect();
        spans.extend(root_line_spans(&nl));
        if old_inside_root(disk_text, &disk_lines, &old) {
            spans.push((0, 1_000_000_000));
        }
    }
    spans
}

#[cfg(test)]
mod tests;
