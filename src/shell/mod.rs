mod format;
mod session;

pub use format::{format_duration, format_value, render_table};
pub use session::{Shell, ShellEvent, default_shell_db_config, help_text};

use std::io::{BufRead, Write};
use std::path::PathBuf;

use crate::error::{Error, Result};

pub fn run_repl<R: BufRead, W: Write>(
    mut input: R,
    mut output: W,
    initial_db: Option<PathBuf>,
) -> Result<()> {
    let mut shell = Shell::new();
    if let Some(path) = initial_db {
        shell.connect(&path, &mut output)?;
    }

    writeln!(
        output,
        "ShrimpSQL shell. Type HELP for commands, EXIT to quit."
    )?;
    output.flush()?;

    let mut line_buf = String::new();
    loop {
        let prompt = if shell.has_pending_sql() {
            "...> "
        } else if shell.has_database() {
            "shrimp> "
        } else {
            "shrimp (no db)> "
        };
        write!(output, "{prompt}")?;
        output.flush()?;

        line_buf.clear();
        let n = input.read_line(&mut line_buf)?;
        if n == 0 {
            writeln!(output)?;
            shell.close_database(&mut output)?;
            break;
        }

        match shell.feed_line(line_buf.as_str(), &mut output)? {
            ShellEvent::Continue => {}
            ShellEvent::Exit => {
                shell.close_database(&mut output)?;
                writeln!(output, "bye")?;
                break;
            }
        }
    }
    Ok(())
}

pub fn parse_shell_args(args: &mut impl Iterator<Item = String>) -> Result<Option<PathBuf>> {
    let path = args.next().map(PathBuf::from);
    if let Some(extra) = args.next() {
        return Err(Error::Usage(format!("unexpected argument: {extra}")));
    }
    Ok(path)
}
