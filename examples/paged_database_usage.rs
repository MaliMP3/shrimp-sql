use shrimp_sql::{BTreeConfig, Database, Durability, Error, PagedDatabase, PagedDatabaseConfig};
use tempfile::tempdir;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempdir()?;
    let path = dir.path().join("shrimp-paged.db");

    {
        let db = PagedDatabase::create(&path)?;
        db.put(b"user:1", b"Ana")?;
        db.put(b"user:2", b"Miguel")?;
        assert_eq!(db.get(b"user:1")?, Some(b"Ana".to_vec()));
        assert!(db.exists(b"user:2")?);
        assert_eq!(db.len()?, 2);

        db.put(b"user:1", b"Ana Costa")?;
        assert_eq!(db.get(b"user:1")?, Some(b"Ana Costa".to_vec()));

        db.validate()?;
        db.flush()?;
        db.close()?;
        println!("criou e fechou {}", path.display());
    }

    {
        let db = PagedDatabase::open(&path)?;
        assert_eq!(db.get(b"user:1")?, Some(b"Ana Costa".to_vec()));
        assert_eq!(db.len()?, 2);
        db.close()?;
    }

    {
        let other = dir.path().join("auto.db");
        let db = PagedDatabase::open_or_create(&other)?;
        db.put(b"k", b"v")?;
        db.close()?;
        let db = PagedDatabase::open_or_create(&other)?;
        assert_eq!(db.get(b"k")?, Some(b"v".to_vec()));
        db.close()?;
    }

    {
        let custom = dir.path().join("custom.db");
        let cfg = PagedDatabaseConfig {
            durability: Durability::Synchronous,
            pool_frames: 16,
            btree: BTreeConfig {
                max_key_len: 64,
                max_val_len: 256,
            },
        };
        let db = PagedDatabase::create_with_config(&custom, cfg)?;
        db.put(b"id", b"42")?;
        let report = db.compact()?;
        println!(
            "compact pages {} -> {} (live {})",
            report.pages_before, report.pages_after, report.live_pages
        );
        assert_eq!(db.get(b"id")?, Some(b"42".to_vec()));
        db.close()?;
        println!("Synchronous paged round-trip ok");
    }

    {
        let v1 = dir.path().join("legacy.db");
        {
            let db = Database::open(&v1)?;
            db.set(b"legacy", b"data")?;
            db.flush()?;
            db.close()?;
        }
        let before = std::fs::read(&v1)?;
        match PagedDatabase::open(&v1) {
            Err(Error::InvalidHeader { reason }) => {
                println!("v1 rejeitado como esperado: {reason}");
            }
            other => panic!("esperava InvalidHeader, got {other:?}"),
        }
        assert_eq!(
            std::fs::read(&v1)?,
            before,
            "open paged não pode alterar v1"
        );
    }

    Ok(())
}
