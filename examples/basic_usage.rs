//! Basic persistence example for ShrimpSQL.

use std::error::Error;

use shrimp_sql::Database;
use tempfile::tempdir;

fn main() -> Result<(), Box<dyn Error>> {
    let dir = tempdir()?;
    let path = dir.path().join("shrimp.db");

    {
        let db = Database::open(&path)?;
        db.set(b"user:1", b"Carlos")?;
        db.set(b"user:2", b"Ana")?;
        db.set(b"user:3", b"Miguel")?;
        db.flush()?;
        println!("wrote 3 records to {}", path.display());
    }

    {
        let db = Database::open(&path)?;
        for key in [b"user:1", b"user:2", b"user:3"] {
            let value = db.get(key)?.expect("key should exist after reopen");
            println!(
                "{} = {}",
                String::from_utf8_lossy(key),
                String::from_utf8_lossy(&value)
            );
        }
    }

    Ok(())
}
