mod banner;

use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

use shrimp_sql::{Database, Error, Result};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let Some(command) = args.next() else {
        let _ = banner::print_welcome(&mut io::stdout());
        print_usage();
        return Err(Error::Usage("missing command".into()));
    };

    match command.as_str() {
        "init" => {
            let path = require_arg(args.next(), "path")?;
            reject_extra(&mut args)?;
            let db = Database::open(&path)?;
            db.flush()?;
            println!("initialized {}", db.path()?.display());
        }
        "set" => {
            let path = require_arg(args.next(), "path")?;
            let key = require_arg(args.next(), "key")?;
            let value = require_arg(args.next(), "value")?;
            reject_extra(&mut args)?;
            let db = Database::open(&path)?;
            db.set(key.as_bytes(), value.as_bytes())?;
            db.flush()?;
            println!("ok");
        }
        "get" => {
            let path = require_arg(args.next(), "path")?;
            let key = require_arg(args.next(), "key")?;
            reject_extra(&mut args)?;
            let db = Database::open(&path)?;
            match db.get(key.as_bytes())? {
                Some(value) => {
                    println!("{}", String::from_utf8_lossy(&value));
                }
                None => {
                    println!("(nil)");
                    return Err(Error::Usage(format!("key not found: {key}")));
                }
            }
        }
        "delete" => {
            let path = require_arg(args.next(), "path")?;
            let key = require_arg(args.next(), "key")?;
            reject_extra(&mut args)?;
            let db = Database::open(&path)?;
            db.delete(key.as_bytes())?;
            db.flush()?;
            println!("ok");
        }
        "exists" => {
            let path = require_arg(args.next(), "path")?;
            let key = require_arg(args.next(), "key")?;
            reject_extra(&mut args)?;
            let db = Database::open(&path)?;
            println!("{}", db.exists(key.as_bytes())?);
        }
        "scan" => {
            let path = require_arg(args.next(), "path")?;
            reject_extra(&mut args)?;
            let db = Database::open(&path)?;
            let mut entries = db.scan()?;
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            for (key, value) in entries {
                println!(
                    "{}\t{}",
                    String::from_utf8_lossy(&key),
                    String::from_utf8_lossy(&value)
                );
            }
        }
        "welcome" => {
            reject_extra(&mut args)?;
            banner::print_welcome(&mut io::stdout()).map_err(Error::from)?;
        }
        "help" | "-h" | "--help" => {
            reject_extra(&mut args)?;
            let _ = banner::print_welcome(&mut io::stdout());
            print_usage();
        }
        other => {
            print_usage();
            return Err(Error::Usage(format!("unknown command: {other}")));
        }
    }

    Ok(())
}

fn require_arg(arg: Option<String>, name: &str) -> Result<String> {
    arg.ok_or_else(|| Error::Usage(format!("missing argument: {name}")))
}

fn reject_extra(args: &mut impl Iterator<Item = String>) -> Result<()> {
    if let Some(extra) = args.next() {
        return Err(Error::Usage(format!("unexpected argument: {extra}")));
    }
    Ok(())
}

fn print_usage() {
    let _ = writeln!(
        io::stderr(),
        "\
shrimp-cli - ShrimpSQL development CLI

Usage:
  shrimp-cli welcome
  shrimp-cli init   <path>
  shrimp-cli set    <path> <key> <value>
  shrimp-cli get    <path> <key>
  shrimp-cli delete <path> <key>
  shrimp-cli exists <path> <key>
  shrimp-cli scan   <path>
  shrimp-cli help

Notes:
  Keys/values are treated as UTF-8 text on the CLI.
  Non-UTF-8 bytes are shown with Unicode replacement characters.
  Use the Rust API for exact binary payloads.
"
    );
}

#[cfg(test)]
mod cli_arg_tests {
    use super::{reject_extra, require_arg};
    use shrimp_sql::Error;

    #[test]
    fn missing_arg_errors() {
        let err = require_arg(None, "path").unwrap_err();
        assert!(matches!(err, Error::Usage(_)));
    }

    #[test]
    fn extra_arg_errors() {
        let mut it = vec!["extra".to_string()].into_iter();
        let err = reject_extra(&mut it).unwrap_err();
        assert!(matches!(err, Error::Usage(_)));
    }
}
