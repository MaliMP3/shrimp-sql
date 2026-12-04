use std::process::Command;

use tempfile::tempdir;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_shrimp-cli"))
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).trim().to_string()
}

#[test]
fn paged_init_put_get_exists_validate_compact_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("ocean.db");
    let path_s = path.to_str().unwrap();

    let init = cli().args(["paged", "init", path_s]).output().unwrap();
    assert!(init.status.success(), "{}", stderr(&init));
    assert!(stdout(&init).contains("initialized"));

    let put1 = cli()
        .args([
            "paged",
            "put",
            path_s,
            "camaroes:sete-barbas",
            "Camarão sete-barbas",
        ])
        .output()
        .unwrap();
    assert!(put1.status.success(), "{}", stderr(&put1));

    let put2 = cli()
        .args([
            "paged",
            "put",
            path_s,
            "camaroes:pistola",
            "Camarão-pistola",
        ])
        .output()
        .unwrap();
    assert!(put2.status.success(), "{}", stderr(&put2));

    let get = cli()
        .args(["paged", "get", path_s, "camaroes:sete-barbas"])
        .output()
        .unwrap();
    assert!(get.status.success(), "{}", stderr(&get));
    assert_eq!(stdout(&get), "Camarão sete-barbas");

    let exists = cli()
        .args(["paged", "exists", path_s, "camaroes:pistola"])
        .output()
        .unwrap();
    assert!(exists.status.success(), "{}", stderr(&exists));
    assert_eq!(stdout(&exists), "true");

    let missing = cli()
        .args(["paged", "exists", path_s, "camaroes:fantasma"])
        .output()
        .unwrap();
    assert!(missing.status.success(), "{}", stderr(&missing));
    assert_eq!(stdout(&missing), "false");

    let validate = cli().args(["paged", "validate", path_s]).output().unwrap();
    assert!(validate.status.success(), "{}", stderr(&validate));
    assert_eq!(stdout(&validate), "ok");

    let compact = cli().args(["paged", "compact", path_s]).output().unwrap();
    assert!(compact.status.success(), "{}", stderr(&compact));
    let compact_out = stdout(&compact);
    assert!(compact_out.contains("compacted"), "{compact_out}");
    assert!(compact_out.contains("pages_before="), "{compact_out}");
    assert!(compact_out.contains("pages_after="), "{compact_out}");

    let get_after = cli()
        .args(["paged", "get", path_s, "camaroes:pistola"])
        .output()
        .unwrap();
    assert!(get_after.status.success(), "{}", stderr(&get_after));
    assert_eq!(stdout(&get_after), "Camarão-pistola");
}

#[test]
fn paged_persists_across_process_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("reopen.db");
    let path_s = path.to_str().unwrap();

    assert!(
        cli()
            .args(["paged", "init", path_s])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        cli()
            .args([
                "paged",
                "put",
                path_s,
                "camaroes:carabineiro",
                "Camarão-carabineiro",
            ])
            .output()
            .unwrap()
            .status
            .success()
    );

    let get = cli()
        .args(["paged", "get", path_s, "camaroes:carabineiro"])
        .output()
        .unwrap();
    assert!(get.status.success(), "{}", stderr(&get));
    assert_eq!(stdout(&get), "Camarão-carabineiro");
}

#[test]
fn paged_rejects_v1_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("v1.db");
    let path_s = path.to_str().unwrap();

    let init_v1 = cli().args(["init", path_s]).output().unwrap();
    assert!(init_v1.status.success(), "{}", stderr(&init_v1));

    let set = cli()
        .args(["set", path_s, "camaroes:x", "y"])
        .output()
        .unwrap();
    assert!(set.status.success(), "{}", stderr(&set));

    let paged_get = cli()
        .args(["paged", "get", path_s, "camaroes:x"])
        .output()
        .unwrap();
    assert!(!paged_get.status.success());
    assert_ne!(paged_get.status.code(), Some(0));
    let err = stderr(&paged_get);
    assert!(
        err.contains("invalid database header") || err.contains("SHRIMPSQ") || err.contains("v1"),
        "{err}"
    );
}

#[test]
fn v1_rejects_paged_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("paged.db");
    let path_s = path.to_str().unwrap();

    assert!(
        cli()
            .args(["paged", "init", path_s])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        cli()
            .args(["paged", "put", path_s, "camaroes:x", "y"])
            .output()
            .unwrap()
            .status
            .success()
    );

    let v1_get = cli().args(["get", path_s, "camaroes:x"]).output().unwrap();
    assert!(!v1_get.status.success());
    assert_ne!(v1_get.status.code(), Some(0));
    let err = stderr(&v1_get);
    assert!(
        err.contains("invalid database header")
            || err.contains("magic")
            || err.contains("Unsupported")
            || err.contains("corrupt"),
        "{err}"
    );
}

#[test]
fn paged_invalid_args_fail_with_nonzero_exit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("args.db");
    let path_s = path.to_str().unwrap();
    assert!(
        cli()
            .args(["paged", "init", path_s])
            .output()
            .unwrap()
            .status
            .success()
    );

    let missing_sub = cli().args(["paged"]).output().unwrap();
    assert!(!missing_sub.status.success());

    let missing_key = cli().args(["paged", "get", path_s]).output().unwrap();
    assert!(!missing_key.status.success());

    let extra = cli()
        .args(["paged", "validate", path_s, "extra"])
        .output()
        .unwrap();
    assert!(!extra.status.success());

    let unknown = cli().args(["paged", "scan", path_s]).output().unwrap();
    assert!(!unknown.status.success());
    assert!(stderr(&unknown).contains("unknown paged subcommand"));
}

#[test]
fn paged_get_missing_key_nonzero_exit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("nil.db");
    let path_s = path.to_str().unwrap();
    assert!(
        cli()
            .args(["paged", "init", path_s])
            .output()
            .unwrap()
            .status
            .success()
    );

    let get = cli()
        .args(["paged", "get", path_s, "camaroes:ausente"])
        .output()
        .unwrap();
    assert!(!get.status.success());
    assert_eq!(stdout(&get), "(nil)");
}
