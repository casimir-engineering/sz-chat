//! Run separately because diagnostics opt-out is deliberately process-wide.
#![cfg(feature = "online")]

use std::{fs, process::Command};
use szfriends_helper::log;

#[test]
fn private_host() {
    const CHILD: &str = "SZCHAT_PRIVATE_LOG_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "private_host", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert!(!String::from_utf8_lossy(&output.stdout).contains("sensitive-marker"));
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let names = ["friends.log", "friends.log.1", "friends.log.2", "helper.log", "helper.log.1"];
    for name in names {
        fs::write(path.join(name), "sensitive-marker").unwrap();
    }
    fs::write(path.join("untouched"), "keep").unwrap();
    log::disable_diagnostics();
    log::write(format_args!("sensitive-marker before startup"));
    log::open(path);
    log::write(format_args!("sensitive-marker desktop"));
    log::keep_on_phone(path);
    log::write(format_args!("sensitive-marker phone"));
    for name in names {
        assert!(!path.join(name).exists());
    }
    assert_eq!(fs::read(path.join("untouched")).unwrap(), b"keep");
}
