use std::fmt::Write as _;
use std::time::Duration;

use crate::query::ExecuteOutput;
use crate::query::semantic::DataType;
use crate::relational::Value;

pub fn render_table(out: &ExecuteOutput, elapsed: Duration) -> String {
    let ncols = out.columns.len();
    if ncols == 0 {
        return format!(
            "(0 columns, {} rows, {})",
            out.tuples.len(),
            format_duration(elapsed)
        );
    }

    let headers: Vec<String> = out
        .columns
        .iter()
        .map(|c| format!("{}:{}", c.name, type_label(c.data_type)))
        .collect();

    let mut widths: Vec<usize> = headers.iter().map(|h| display_width(h)).collect();
    let mut cells: Vec<Vec<String>> = Vec::with_capacity(out.tuples.len());
    for tuple in &out.tuples {
        let mut row = Vec::with_capacity(ncols);
        for (i, width) in widths.iter_mut().enumerate().take(ncols) {
            let text = match tuple.get(i) {
                Some(v) => format_value(v),
                None => String::new(),
            };
            let w = display_width(&text);
            if w > *width {
                *width = w;
            }
            row.push(text);
        }
        cells.push(row);
    }

    let mut buf = String::new();
    write_row(&mut buf, &headers, &widths);
    write_sep(&mut buf, &widths);
    for row in &cells {
        write_row(&mut buf, row, &widths);
    }
    let _ = writeln!(
        buf,
        "({} {}, {})",
        out.tuples.len(),
        if out.tuples.len() == 1 { "row" } else { "rows" },
        format_duration(elapsed)
    );
    buf
}

pub fn format_value(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Boolean(b) => {
            if *b {
                "TRUE".into()
            } else {
                "FALSE".into()
            }
        }
        Value::Integer(i) => i.to_string(),
        Value::Float(f) => {
            if f.is_nan() {
                "NaN".into()
            } else if *f == 0.0 && f.is_sign_negative() {
                "-0".into()
            } else {
                f.to_string()
            }
        }
        Value::String(s) => s.clone(),
    }
}

pub fn format_duration(elapsed: Duration) -> String {
    let micros = elapsed.as_micros();
    if micros < 1_000 {
        format!("{micros} µs")
    } else if micros < 1_000_000 {
        format!("{:.2} ms", micros as f64 / 1_000.0)
    } else {
        format!("{:.2} s", elapsed.as_secs_f64())
    }
}

fn type_label(dt: DataType) -> &'static str {
    match dt {
        DataType::Boolean => "Boolean",
        DataType::Integer => "Integer",
        DataType::Float => "Float",
        DataType::String => "String",
        DataType::Null => "Null",
    }
}

fn display_width(s: &str) -> usize {
    s.chars().count()
}

fn write_row(buf: &mut String, cells: &[String], widths: &[usize]) {
    for (i, cell) in cells.iter().enumerate() {
        if i > 0 {
            buf.push_str(" | ");
        }
        let pad = widths[i].saturating_sub(display_width(cell));
        buf.push_str(cell);
        for _ in 0..pad {
            buf.push(' ');
        }
    }
    buf.push('\n');
}

fn write_sep(buf: &mut String, widths: &[usize]) {
    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            buf.push_str("-+-");
        }
        for _ in 0..*w {
            buf.push('-');
        }
    }
    buf.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::execute::{ExecuteOutput, Tuple, TupleSchema};
    use crate::query::physical::PhysicalField;
    use crate::query::semantic::DataType;
    use crate::relational::Value;
    use std::time::Duration;

    #[test]
    fn table_includes_headers_types_and_footer() {
        let out = ExecuteOutput {
            columns: vec![
                PhysicalField {
                    name: "nome".into(),
                    data_type: DataType::String,
                },
                PhysicalField {
                    name: "id".into(),
                    data_type: DataType::Integer,
                },
            ],
            schema: TupleSchema::new(vec![], 2).unwrap(),
            tuples: vec![
                Tuple::new(vec![Value::String("Ana".into()), Value::Integer(1)]),
                Tuple::new(vec![Value::Null, Value::Integer(2)]),
            ],
        };
        let text = render_table(&out, Duration::from_millis(3));
        assert!(text.contains("nome:String"));
        assert!(text.contains("id:Integer"));
        assert!(text.contains("Ana"));
        assert!(text.contains("NULL"));
        assert!(text.contains("(2 rows"));
    }
}
