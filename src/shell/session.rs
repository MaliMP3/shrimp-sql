use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::config::Durability;
use crate::engine::{PagedDatabase, PagedDatabaseConfig};
use crate::error::Result;
use crate::query::{RunOutput, run_sql};
use crate::relational::{PersistentCatalog, load_catalog};
use crate::shell::format::render_table;
use crate::storage::page::BTreeConfig;

pub fn default_shell_db_config() -> PagedDatabaseConfig {
    PagedDatabaseConfig {
        durability: Durability::Buffered,
        pool_frames: 64,
        btree: BTreeConfig {
            max_key_len: 64,
            max_val_len: 512,
        },
    }
}

pub fn help_text() -> &'static str {
    "\
ShrimpSQL interactive shell
===========================

Shell commands (not language keywords):
  CONNECT <path>    Open or create a PagedDatabase (SHRPAGE) at <path>.
                    Replaces any currently open database.
  TABLES            List relational tables in the open catalog.
  HELP              Show this help.
  CLEAR             Clear the terminal (ANSI, when supported).
  EXIT | QUIT       Close the database (if any) and leave the shell.

Queries (ShrimpSQL language, end with ';'):
  HATCH TABLE ...   Create a relational table.
  ADD INTO ...      Insert rows (literal VALUES only).
  UPDATE ... SET    Update rows (optional WHERE).
  FISH OUT ...      Delete rows (optional WHERE).
  SINK TABLE ...    Drop a table and its rows.
  BRINGME ...       SELECT-like query (joins via GLUE WITH, WHERE, …).

Notes:
  - JOIN in the language is GLUE WITH (two words). CONNECT opens a file.
  - A database must be open (CONNECT) before running statements.
  - `shrimp-cli paged put` writes opaque KV pairs. Those are NOT tables.
  - RESHAPE TABLE is not supported yet.

Examples:
  CONNECT ./data/demo.db
  HATCH TABLE camaroes (
    id INTEGER NOT NULL,
    nome STRING NOT NULL
  );
  ADD INTO camaroes (id, nome) VALUES (1, 'Ana');
  UPDATE camaroes SET nome = 'Ana Paula' WHERE id = 1;
  BRINGME * FROM camaroes LIMIT 10;
  FISH OUT camaroes WHERE id = 1;
  SINK TABLE camaroes;
"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellEvent {
    Continue,
    Exit,
}

struct OpenDatabase {
    path: PathBuf,
    db: PagedDatabase,
    catalog: PersistentCatalog,
}

#[derive(Default)]
pub struct Shell {
    open: Option<OpenDatabase>,
    sql_buffer: String,
}

impl Shell {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn has_database(&self) -> bool {
        self.open.is_some()
    }

    pub fn has_pending_sql(&self) -> bool {
        !self.sql_buffer.trim().is_empty()
    }

    pub fn database_path(&self) -> Option<&Path> {
        self.open.as_ref().map(|o| o.path.as_path())
    }

    pub fn feed_line<W: Write>(&mut self, line: &str, out: &mut W) -> Result<ShellEvent> {
        let line = trim_newline(line);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("--") {
            return Ok(ShellEvent::Continue);
        }

        if self.has_pending_sql() {
            self.append_sql_line(line);
            if statement_complete(&self.sql_buffer) {
                self.execute_buffered_sql(out)?;
            }
            return Ok(ShellEvent::Continue);
        }

        if let Some(event) = self.try_meta(trimmed, out)? {
            return Ok(event);
        }

        self.append_sql_line(line);
        if statement_complete(&self.sql_buffer) {
            self.execute_buffered_sql(out)?;
        }
        Ok(ShellEvent::Continue)
    }

    pub fn connect<W: Write>(&mut self, path: &Path, out: &mut W) -> Result<()> {
        self.close_database(out)?;
        let config = default_shell_db_config();
        let db = match PagedDatabase::open_or_create_with_config(path, config) {
            Ok(db) => db,
            Err(err) => {
                writeln!(
                    out,
                    "error: failed to open or create database at {}: {err}",
                    path.display()
                )?;
                return Ok(());
            }
        };
        let catalog = match load_catalog(&db) {
            Ok(cat) => cat,
            Err(err) => {
                let _ = db.close();
                writeln!(
                    out,
                    "error: failed to load catalog from {}: {err}",
                    path.display()
                )?;
                return Ok(());
            }
        };
        let path_buf = path.to_path_buf();
        let table_count = catalog.schemas().count();
        writeln!(out, "opened {}", path_buf.display())?;
        if table_count == 0 {
            writeln!(
                out,
                "note: no relational tables yet. Create one with HATCH TABLE,\n\
                   then ADD INTO / BRINGME. (`paged put` KV keys are not tables.)\n\
                   See examples/shell_playbook.shrimp for a full session."
            )?;
        } else {
            writeln!(
                out,
                "catalog: {table_count} table{}",
                if table_count == 1 { "" } else { "s" }
            )?;
        }
        self.open = Some(OpenDatabase {
            path: path_buf,
            db,
            catalog,
        });
        Ok(())
    }

    pub fn close_database<W: Write>(&mut self, out: &mut W) -> Result<()> {
        if let Some(open) = self.open.take() {
            drop(open.catalog);
            if let Err(err) = open.db.flush() {
                let _ = open.db.close();
                return Err(err);
            }
            open.db.close()?;
            writeln!(out, "closed {}", open.path.display())?;
        }
        Ok(())
    }

    fn try_meta<W: Write>(&mut self, trimmed: &str, out: &mut W) -> Result<Option<ShellEvent>> {
        let (cmd, rest) = split_first_word(trimmed);
        let upper = cmd.to_ascii_uppercase();
        match upper.as_str() {
            "HELP" | "?" => {
                if !rest.is_empty() {
                    writeln!(out, "error: HELP takes no arguments")?;
                    return Ok(Some(ShellEvent::Continue));
                }
                write!(out, "{}", help_text())?;
                Ok(Some(ShellEvent::Continue))
            }
            "CLEAR" => {
                if !rest.is_empty() {
                    writeln!(out, "error: CLEAR takes no arguments")?;
                    return Ok(Some(ShellEvent::Continue));
                }
                write!(out, "\u{001b}[2J\u{001b}[H")?;
                Ok(Some(ShellEvent::Continue))
            }
            "TABLES" => {
                if !rest.is_empty() {
                    writeln!(out, "error: TABLES takes no arguments")?;
                    return Ok(Some(ShellEvent::Continue));
                }
                self.print_tables(out)?;
                Ok(Some(ShellEvent::Continue))
            }
            "EXIT" | "QUIT" => {
                if !rest.is_empty() {
                    writeln!(out, "error: {upper} takes no arguments")?;
                    return Ok(Some(ShellEvent::Continue));
                }
                Ok(Some(ShellEvent::Exit))
            }
            "CONNECT" => {
                if rest.is_empty() {
                    writeln!(out, "error: usage: CONNECT <path>")?;
                    return Ok(Some(ShellEvent::Continue));
                }
                self.connect(Path::new(rest), out)?;
                Ok(Some(ShellEvent::Continue))
            }
            _ => Ok(None),
        }
    }

    fn append_sql_line(&mut self, line: &str) {
        if !self.sql_buffer.is_empty() {
            self.sql_buffer.push('\n');
        }
        self.sql_buffer.push_str(line);
    }

    fn execute_buffered_sql<W: Write>(&mut self, out: &mut W) -> Result<()> {
        let sql = std::mem::take(&mut self.sql_buffer);
        let sql = sql.trim();
        if sql.is_empty() {
            return Ok(());
        }

        let Some(open) = self.open.as_mut() else {
            writeln!(
                out,
                "error: no database open; use CONNECT <path> before running queries"
            )?;
            return Ok(());
        };

        let started = Instant::now();
        match run_sql(sql, &open.db, &mut open.catalog) {
            Ok(RunOutput::Query(result)) => {
                let elapsed = started.elapsed();
                write!(out, "{}", render_table(&result, elapsed))?;
            }
            Ok(RunOutput::Mutate { message }) => {
                let _ = open.db.flush();
                writeln!(
                    out,
                    "ok: {message} ({})",
                    crate::shell::format_duration(started.elapsed())
                )?;
            }
            Err(err) => {
                writeln!(out, "error: {err}")?;
                let msg = err.to_string();
                if msg.contains("unknown table") {
                    writeln!(
                        out,
                        "hint: HATCH TABLE to create, or TABLES to list. KV keys from\n\
                              `paged put` are not visible to BRINGME."
                    )?;
                }
            }
        }
        Ok(())
    }

    fn print_tables<W: Write>(&self, out: &mut W) -> Result<()> {
        let Some(open) = self.open.as_ref() else {
            writeln!(out, "error: no database open; use CONNECT <path> first")?;
            return Ok(());
        };
        let mut names: Vec<_> = open
            .catalog
            .schemas()
            .map(|s| (s.id.0, s.name.clone(), s.columns.len()))
            .collect();
        names.sort_by_key(|(id, _, _)| *id);
        if names.is_empty() {
            writeln!(out, "(no tables)")?;
            return Ok(());
        }
        writeln!(out, "table_id | name | columns")?;
        for (id, name, ncols) in names {
            writeln!(out, "{id:>8} | {name} | {ncols}")?;
        }
        Ok(())
    }
}

fn trim_newline(s: &str) -> &str {
    s.trim_end_matches(['\r', '\n'])
}

fn split_first_word(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    match s.find(char::is_whitespace) {
        Some(i) => {
            let cmd = &s[..i];
            let rest = s[i..].trim_start();
            (cmd, rest)
        }
        None => (s, ""),
    }
}

fn statement_complete(sql: &str) -> bool {
    let mut in_string = false;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                } else {
                    in_string = false;
                }
            }
            continue;
        }
        match c {
            '\'' => in_string = true,
            ';' => return true,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statement_complete_respects_strings() {
        assert!(!statement_complete("BRINGME * FROM t"));
        assert!(statement_complete("BRINGME * FROM t;"));
        assert!(!statement_complete("BRINGME * FROM t WHERE n = 'a;b'"));
        assert!(statement_complete("BRINGME * FROM t WHERE n = 'a;b';"));
        assert!(statement_complete("BRINGME * FROM t WHERE n = 'a''b';"));
    }

    #[test]
    fn glue_with_two_words_is_not_meta() {
        let mut shell = Shell::new();
        let mut out = Vec::new();

        shell
            .feed_line("GLUE WITH habitats ON x = y;", &mut out)
            .unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("no database open"));
        assert!(!shell.has_pending_sql());
    }
}
