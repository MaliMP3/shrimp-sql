use std::error::Error;

use shrimp_sql::{Database, DatabaseConfig, Durability};
use tempfile::tempdir;

fn main() -> Result<(), Box<dyn Error>> {
    let dir = tempdir()?;
    let path = dir.path().join("shrimp-v1.db");

    {
        let db = Database::open(&path)?;
        db.set(b"user:1", b"Carlos")?;
        db.set(b"user:2", b"Ana")?;
        db.set(b"user:3", b"Miguel")?;
        assert_eq!(db.get(b"user:1")?, Some(b"Carlos".to_vec()));
        assert!(db.exists(b"user:2")?);
        assert_eq!(db.len()?, 3);

        db.set(b"user:1", b"Carlos Silva")?;
        assert_eq!(db.get(b"user:1")?, Some(b"Carlos Silva".to_vec()));

        db.delete(b"user:3")?;
        assert!(!db.exists(b"user:3")?);

        let mut keys: Vec<_> = db
            .scan()?
            .into_iter()
            .map(|(k, _)| String::from_utf8_lossy(&k).into_owned())
            .collect();
        keys.sort();
        println!("scan (vivo): {keys:?}");

        db.flush()?;
        db.close()?;
        println!("escreveu e fechou {}", path.display());
    }

    {
        let db = Database::open(&path)?;
        assert_eq!(db.get(b"user:1")?, Some(b"Carlos Silva".to_vec()));
        assert_eq!(db.get(b"user:3")?, None);
        assert_eq!(db.len()?, 2);
        db.close()?;
    }

    {
        let sync_path = dir.path().join("shrimp-sync.db");
        let cfg = DatabaseConfig::with_durability(Durability::Synchronous);
        let db = Database::open_with_config(&sync_path, cfg)?;
        db.set(b"durable", b"1")?;
        db.close()?;

        let db = Database::open(&sync_path)?;
        assert_eq!(db.get(b"durable")?, Some(b"1".to_vec()));
        println!("Synchronous round-trip ok em {}", db.path()?.display());
        db.close()?;
    }

    Ok(())
}
