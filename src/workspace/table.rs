//! A bounded view, not a new storage format. Render only after validation.
use super::fit;
use serde_json::Value;
use std::fmt::Write;
use unicode_width::UnicodeWidthStr;

const ROWS: usize = 20;
const COLS: usize = 8;
const LIMIT: usize = 256 * 1024;

#[derive(Default)]
struct Table {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    more: bool,
}

fn clean(s: &str) -> String {
    let mut text = String::new();
    for c in s.chars() {
        if c.is_control() {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text
}

fn json(data: &str) -> Result<Table, String> {
    let v: Value = serde_json::from_str(data).map_err(|e| format!("JSON: {e}"))?;
    let rows = match &v {
        Value::Array(rows) => rows.as_slice(),
        _ => std::slice::from_ref(&v),
    };
    if rows.is_empty() {
        return Err("JSON: 空の配列です".into());
    }
    let mut table = Table {
        more: rows.len() > ROWS,
        ..Default::default()
    };
    let objects = rows.iter().all(Value::is_object);
    if objects {
        for row in rows.iter().take(ROWS) {
            for key in row.as_object().unwrap().keys() {
                if !table.headers.contains(key) {
                    if table.headers.len() == COLS {
                        table.more = true;
                        break;
                    }
                    table.headers.push(key.clone());
                }
            }
        }
    }
    let single = table.headers.is_empty();
    if single {
        table.headers.push("value".into());
    }
    for row in rows.iter().take(ROWS) {
        table.rows.push(
            table
                .headers
                .iter()
                .map(|key| match if single { Some(row) } else { row.get(key) } {
                    None => String::new(),
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                })
                .collect(),
        );
    }
    Ok(table)
}

// Commas and CR/LF inside quotes are data. Only doubled quotes may escape a
// quote. Check the column count even for rows outside the display window.
fn csv(data: &str) -> Result<Table, String> {
    let mut table = Table::default();
    let mut input = data.chars().peekable();
    let mut expected = None;
    while input.peek().is_some() {
        let mut row = vec![];
        let mut count = 0;
        loop {
            let mut field = String::new();
            if input.next_if_eq(&'"').is_some() {
                loop {
                    match input.next() {
                        None => return Err("CSV: 引用符が閉じていません".into()),
                        Some('"') if input.next_if_eq(&'"').is_some() => field.push('"'),
                        Some('"') => break,
                        Some(c) => field.push(c),
                    }
                }
            } else {
                while let Some(c) = input.next_if(|c| !matches!(c, ',' | '\r' | '\n' | '"')) {
                    field.push(c);
                }
            }
            count += 1;
            if count <= COLS {
                row.push(field);
            } else {
                table.more = true;
            }
            match input.next() {
                Some(',') => continue,
                Some('\r') => {
                    input.next_if_eq(&'\n');
                    break;
                }
                Some('\n') | None => break,
                _ => return Err("CSV: 引用符の位置が不正です".into()),
            }
        }
        match expected {
            None => {
                expected = Some(count);
                table.headers = row;
            }
            Some(n) if n != count => return Err("CSV: 列数が一致しません".into()),
            _ if table.rows.len() < ROWS => table.rows.push(row),
            _ => table.more = true,
        }
    }
    Ok(table)
}

pub(super) fn render(bytes: &[u8], format: &str, width: usize) -> Result<String, String> {
    if bytes.len() > LIMIT {
        return Err("table: 256 KiB までです".into());
    }
    let data = std::str::from_utf8(bytes).map_err(|_| "table: UTF-8 が必要です")?;
    if data.is_empty() {
        return Err("table: 空の入力です".into());
    }
    let table = match format {
        "json" => json(data)?,
        "csv" => csv(data)?,
        _ => return Err("usage: table NAME json|csv".into()),
    };
    let n = table.headers.len();
    let vertical = width < n * 7;
    let cell = width.saturating_sub(3 * (n - 1)) / n;
    let mut out = String::new();
    let headers: Vec<_> = table.headers.iter().map(|s| clean(s)).collect();
    if vertical {
        for (i, row) in table.rows.iter().enumerate() {
            let _ = writeln!(out, "{}", fit(&format!("#{}", i + 1), width));
            for (key, value) in headers.iter().zip(row) {
                let _ = writeln!(
                    out,
                    "{}",
                    fit(&format!("{}: {}", fit(key, width / 3), clean(value)), width)
                );
            }
        }
    } else {
        for row in std::iter::once(&table.headers).chain(&table.rows) {
            for (i, text) in row.iter().enumerate() {
                if i != 0 {
                    out.push_str(" | ");
                }
                let s = fit(&clean(text), cell);
                out.push_str(&s);
                if i + 1 < n {
                    out.push_str(&" ".repeat(cell.saturating_sub(s.width())));
                }
            }
            out.push('\n');
        }
    }
    if table.more {
        let _ = writeln!(out, "{}", fit("…（一部省略）", width));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_fields_and_control_bytes() {
        let data = "name,note\r\n猫,\"a,b\"\"c\nd\"\r\n犬,\x1b[2J";
        let text = render(data.as_bytes(), "csv", 80).unwrap();
        assert!(text.contains("a,b\"c\\nd") && !text.contains('\x1b'));
        let narrow = render(data.as_bytes(), "csv", 12).unwrap();
        assert!(narrow.contains("#1") && narrow.lines().all(|s| s.width() <= 12));
        let json = render(br#"[{"a":1},{"b":"\u001b"}]"#, "json", 40).unwrap();
        assert!(json.contains('b') && !json.contains('\x1b'));
    }
    #[test]
    fn validate_even_truncated_records() {
        for bad in ["a,b\nc", "a\n\"x", "x,\"a\"b", "a\"b"] {
            assert!(render(bad.as_bytes(), "csv", 40).is_err());
        }
        let rows = "a,b\n".repeat(60);
        assert!(render(rows.as_bytes(), "csv", 40).unwrap().contains("省略"));
        assert!(render(format!("{rows}broken").as_bytes(), "csv", 40).is_err());
        assert!(render(b"[", "json", 40).is_err());
        assert!(render(&vec![0; LIMIT + 1], "csv", 40).is_err());
    }
}
