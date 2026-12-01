//! #637: a panic leaves its message, place and backtrace in the log file; a normal end leaves the clean-exit line, and
//! the next run sees how the one before ended. Its own process: the logger and the panic hook are global.

#[test]
fn panic_is_on_disk_with_its_backtrace() {
    let dir = std::env::temp_dir().join(format!("motor-log-panic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join(motor_log::FILE_NAME);
    assert!(motor_log::init(motor_log::Config { level: motor_log::Level::Normal, env: None, tee_stderr: false }));
    motor_log::install_panic_hook();
    log::info!(target: "sys", "before the file");
    log::debug!(target: "sys", "below the level");
    assert_eq!(motor_log::attach_file(&path).unwrap(), path);
    assert_eq!(motor_log::previous_session(), Some(motor_log::Previous::None));
    motor_log::set_player_name("Testy McTest");
    log::warn!(target: "net", "Testy McTest joined from 192.168.0.7:9000");
    let crash = std::thread::Builder::new().name("crasher".into()).spawn(|| panic!("boom at the hairpin")).unwrap().join();
    assert!(crash.is_err());
    // the hook has flushed: no shutdown needed to see it
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("INFO  sys: before the file"), "{text}");
    assert!(!text.contains("below the level"));
    assert!(text.contains("WARN  net: <player> joined from <addr>:9000"), "{text}");
    // Windows paths use backslashes: compare the file names with forward slashes
    let text = text.replace('\\', "/");
    let panic = text.lines().find(|l| l.contains("ERROR sys: PANIC in thread 'crasher' at")).unwrap_or_else(|| panic!("{text}"));
    assert!(panic.contains("tests/panic.rs") && panic.ends_with("boom at the hairpin"), "{panic}");
    assert!(text.contains("backtrace:") && text.contains("panic_is_on_disk_with_its_backtrace"), "{text}");
    // the release profile keeps line tables for our crates: the frames have their file and line
    assert!(text.lines().any(|l| l.trim_start().starts_with("at ") && l.contains("tests/panic.rs:")), "{text}");
    assert_eq!(text.matches(motor_log::CLEAN_EXIT).count(), 0);
    motor_log::shutdown();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.trim_end().ends_with(motor_log::CLEAN_EXIT));
    let _ = std::fs::remove_dir_all(&dir);
}
