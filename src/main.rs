mod banner;
mod demo_video;

use std::env;
use std::io::{self, BufReader, Write};
use std::process::ExitCode;

use shrimp_sql::shell::{parse_shell_args, run_repl};
use shrimp_sql::{Database, Error, PagedDatabase, Result};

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
        "paged" => run_paged(&mut args)?,
        "shell" => {
            let initial = parse_shell_args(&mut args)?;
            let stdin = BufReader::new(io::stdin());
            let stdout = io::stdout();
            run_repl(stdin, stdout, initial)?;
        }
        "gravar" | "iniciar" => {
            reject_extra(&mut args)?;
            demo_video::run_gravar()?;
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

fn run_paged(args: &mut impl Iterator<Item = String>) -> Result<()> {
    let Some(subcommand) = args.next() else {
        print_paged_usage();
        return Err(Error::Usage("missing paged subcommand".into()));
    };

    match subcommand.as_str() {
        "init" => {
            let path = require_arg(args.next(), "path")?;
            reject_extra(args)?;
            let db = PagedDatabase::create(&path)?;
            db.flush()?;
            println!("initialized {}", db.path()?.display());
            db.close()?;
        }
        "put" => {
            let path = require_arg(args.next(), "path")?;
            let key = require_arg(args.next(), "key")?;
            let value = require_arg(args.next(), "value")?;
            reject_extra(args)?;
            let db = PagedDatabase::open(&path)?;
            db.put(key.as_bytes(), value.as_bytes())?;
            db.flush()?;
            println!("ok");
            db.close()?;
        }
        "get" => {
            let path = require_arg(args.next(), "path")?;
            let key = require_arg(args.next(), "key")?;
            reject_extra(args)?;
            let db = PagedDatabase::open(&path)?;
            match db.get(key.as_bytes())? {
                Some(value) => {
                    println!("{}", String::from_utf8_lossy(&value));
                }
                None => {
                    println!("(nil)");
                    db.close()?;
                    return Err(Error::Usage(format!("key not found: {key}")));
                }
            }
            db.close()?;
        }
        "exists" => {
            let path = require_arg(args.next(), "path")?;
            let key = require_arg(args.next(), "key")?;
            reject_extra(args)?;
            let db = PagedDatabase::open(&path)?;
            println!("{}", db.exists(key.as_bytes())?);
            db.close()?;
        }
        "validate" => {
            let path = require_arg(args.next(), "path")?;
            reject_extra(args)?;
            let db = PagedDatabase::open(&path)?;
            db.validate()?;
            println!("ok");
            db.close()?;
        }
        "compact" => {
            let path = require_arg(args.next(), "path")?;
            reject_extra(args)?;
            let db = PagedDatabase::open(&path)?;
            let report = db.compact()?;
            println!(
                "compacted pages_before={} pages_after={} live={} free={} orphans_dropped={}",
                report.pages_before,
                report.pages_after,
                report.live_pages,
                report.free_pages,
                report.orphans_dropped
            );
            db.close()?;
        }
        "help" | "-h" | "--help" => {
            reject_extra(args)?;
            print_paged_usage();
        }
        other => {
            print_paged_usage();
            return Err(Error::Usage(format!("unknown paged subcommand: {other}")));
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

Formats are incompatible (no automatic migration):
  v1 commands  -> Database / SHRIMPSQ (append-only)
  paged ...    -> PagedDatabase / SHRPAGE (pages + B+Tree)

Usage (v1):
  shrimp-cli welcome
  shrimp-cli init   <path>
  shrimp-cli set    <path> <key> <value>
  shrimp-cli get    <path> <key>
  shrimp-cli delete <path> <key>
  shrimp-cli exists <path> <key>
  shrimp-cli scan   <path>
  shrimp-cli help

Usage (paged / v2):
  shrimp-cli paged init     <path>
  shrimp-cli paged put      <path> <key> <value>
  shrimp-cli paged get      <path> <key>
  shrimp-cli paged exists   <path> <key>
  shrimp-cli paged validate <path>
  shrimp-cli paged compact  <path>
  shrimp-cli paged help

Interactive query shell (BRINGME / PersistentCatalog):
  shrimp-cli shell
  shrimp-cli shell <path>
  cargo run -- shell
  cargo run -- shell ./data/demo.db

Video demo (countdown, type, wait 2s, clear):
  cargo run -- gravar
  cargo run -- iniciar
  ./iniciar

Notes:
  Keys/values are treated as UTF-8 text on the CLI.
  Non-UTF-8 bytes are shown with Unicode replacement characters.
  Use the Rust API for exact binary payloads.
  Shell meta-command CONNECT opens a DB; language JOIN is GLUE WITH.
"
    );
}

fn print_paged_usage() {
    let _ = writeln!(
        io::stderr(),
        "\
shrimp-cli paged - PagedDatabase (SHRPAGE) commands

Usage:
  shrimp-cli paged init     <path>
  shrimp-cli paged put      <path> <key> <value>
  shrimp-cli paged get      <path> <key>
  shrimp-cli paged exists   <path> <key>
  shrimp-cli paged validate <path>
  shrimp-cli paged compact  <path>
  shrimp-cli paged help

Notes:
  Does not open v1 (SHRIMPSQ) files. Formats are incompatible.
  There is no automatic migration between v1 and paged.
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
