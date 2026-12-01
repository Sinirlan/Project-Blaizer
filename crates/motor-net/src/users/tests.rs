use super::*;
use std::sync::OnceLock;

/// One hasher at the lowest cost for every test (making one hashes once).
fn hasher() -> &'static Hasher {
    static H: OnceLock<Hasher> = OnceLock::new();
    H.get_or_init(|| Hasher::new(Cost::TEST).unwrap())
}

fn account(name: &str, role: Role, password: &str) -> Account {
    Account { name: name.into(), role, hash: hasher().hash(password).unwrap(), change: None, generation: 0 }
}

/// A folder of this test's own, gone with it.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("motor-net-users-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_hash_checks_its_own_password_only() {
    let h = hasher();
    let hash = h.hash("correct horse battery").unwrap();
    assert!(hash.starts_with("$argon2id$v=19$m=8,t=1,p=1$"), "{hash}");
    assert_eq!(hash_problem(&hash), None);
    assert!(h.verify("correct horse battery", &hash));
    assert!(!h.verify("correct horse batterY", &hash));
    assert!(!h.verify("correct horse battery ", &hash), "never trimmed");
    assert!(!h.verify("", &hash));
    // the same password twice is two hashes (a new salt each time)
    assert_ne!(hash, h.hash("correct horse battery").unwrap());
    // no account: false, at the cost of a check
    assert!(!h.verify_none("correct horse battery"));
    assert!(!h.verify("x", "not a hash"));
}

#[test]
fn start_passwords_are_random_readable_and_good_passwords() {
    let a = start_password("vera").unwrap();
    assert_eq!(a.len(), 19, "{a}");
    assert!(a.split('-').all(|g| g.len() == 4 && g.bytes().all(|b| START_LETTERS.contains(&b))), "{a}");
    assert_eq!(password_problem("vera", &a), None);
    assert_ne!(a, start_password("vera").unwrap());
    // never the name, also when the name looks like one
    let name = "abcd-efgh-ijkm-npqr";
    assert_eq!(name_problem(name), None);
    assert_ne!(start_password(name).unwrap(), name);
}

#[test]
fn a_start_password_is_good_for_seven_days() {
    let made = 1_795_000_000;
    assert!(!start_expired(made, made));
    assert!(!start_expired(made, made + START_PASSWORD_SECS - 1));
    assert!(start_expired(made, made + START_PASSWORD_SECS));
    assert!(!start_expired(made, made - 3600), "a clock that went back");
    assert_eq!(START_PASSWORD_SECS, 604_800);
}

#[test]
fn a_hash_at_another_cost_is_told() {
    let h = hasher();
    assert!(h.same_cost(&h.hash("a password here").unwrap()));
    let other = Hasher::new(Cost { memory_kib: 16, passes: 1, lanes: 1 }).unwrap();
    assert!(!h.same_cost(&other.hash("a password here").unwrap()) && !h.same_cost("not a hash"));
}

#[test]
fn the_live_cost_is_owasps() {
    // what the server writes: m=19456 (19 MiB), t=2, p=1; the caps are far above it
    let c = Cost::LIVE;
    assert_eq!((c.memory_kib, c.passes, c.lanes), (19_456, 2, 1));
    assert!(c.memory_kib <= MAX_MEMORY_KIB && c.passes <= MAX_PASSES && c.lanes <= MAX_LANES);
}

#[test]
fn a_hash_out_of_range_is_refused() {
    let good = hasher().hash("a password here").unwrap();
    let tail = good.splitn(5, '$').nth(4).unwrap(); // salt$hash
    let with = |head: &str| format!("{head}${tail}");
    assert_eq!(hash_problem(&with("$argon2id$v=19$m=262144,t=16,p=4")), None, "at the caps");
    assert!(hash_problem(&with("$argon2id$v=19$m=262145,t=1,p=1")).unwrap().contains("above the cap"));
    assert!(hash_problem(&with("$argon2id$v=19$m=8,t=17,p=1")).unwrap().contains("above the cap"));
    assert!(hash_problem(&with("$argon2id$v=19$m=64,t=1,p=5")).unwrap().contains("above the cap"));
    assert!(hash_problem(&with("$argon2i$v=19$m=8,t=1,p=1")).unwrap().contains("not argon2id"));
    assert!(hash_problem(&with("$argon2id$v=16$m=8,t=1,p=1")).unwrap().contains("version 19"));
    assert!(hash_problem(&with("$argon2id$m=8,t=1,p=1")).unwrap().contains("version 19"));
    assert!(hash_problem("$argon2id$v=19$m=8,t=1,p=1").is_some(), "no salt, no hash");
    assert!(hash_problem("hunter2hunter2").is_some());
    // and such a hash matches nothing, whatever the password
    assert!(!hasher().verify("a password here", &with("$argon2id$v=19$m=262145,t=1,p=1")));
    // a cost Argon2 itself refuses cannot make a hasher
    assert!(Hasher::new(Cost { memory_kib: 1, passes: 1, lanes: 1 }).is_err());
}

#[test]
fn names_and_passwords() {
    for good in ["a", "Alice", "bob_2", "x.y-z", &"n".repeat(MAX_NAME_CHARS)] {
        assert_eq!(name_problem(good), None, "{good}");
    }
    assert_eq!(name_problem("").unwrap(), "0 characters; 1 to 24");
    assert!(name_problem(&"n".repeat(MAX_NAME_CHARS + 1)).is_some());
    assert!(name_problem("2fast").unwrap().contains("letter"));
    assert!(name_problem("_x").unwrap().contains("letter"));
    assert!(name_problem("al ice").unwrap().contains("only"));
    assert!(name_problem("alïce").unwrap().contains("only"));
    assert!(name_problem("Owner").unwrap().contains("owner token"));
    assert_eq!(name_problem("owners"), None);

    assert_eq!(password_problem("bob", "ten chars!"), None, "spaces count");
    assert_eq!(password_problem("bob", &"p".repeat(MAX_PASSWORD_CHARS)), None);
    assert_eq!(password_problem("bob", "nine char").unwrap(), "9 characters; 10 to 128");
    assert!(password_problem("bob", &"p".repeat(MAX_PASSWORD_CHARS + 1)).is_some());
    assert!(password_problem("bob", "tab\there12345").unwrap().contains("only"));
    assert!(password_problem("bob", "pässwörd1234").unwrap().contains("only"));
    assert!(password_problem("Lancelot_1", "lancelot_1").unwrap().contains("name"));
    // a password is not trimmed: spaces around it count, so this one is 12 characters
    assert_eq!(password_problem("bob", " 1234567890 "), None);
}

#[test]
fn roles_are_ordered_and_spelled() {
    assert!(Role::Viewer < Role::Moderator && Role::Moderator < Role::Admin);
    assert_eq!(Role::ALL.map(Role::word), ["viewer", "moderator", "admin"]);
    assert_eq!((Role::parse("ADMIN"), Role::parse("mod")), (Some(Role::Admin), None));
}

#[test]
fn parse_is_strict_and_names_the_line() {
    let a = account("alice", Role::Admin, "alice's password");
    let ok = format!("\u{feff}# accounts\n\n{} admin {}\r\nBob viewer {} change=1795000000\n", a.name, a.hash, a.hash);
    let list = parse(&ok).unwrap();
    assert_eq!(list.iter().map(|a| (a.name.as_str(), a.role, a.change)).collect::<Vec<_>>(), [("alice", Role::Admin, None), ("Bob", Role::Viewer, Some(1_795_000_000))]);

    let line3 = |bad: &str| parse(&format!("# x\n{} admin {}\n{bad}\n", a.name, a.hash)).unwrap_err();
    assert_eq!(line3("bob viewer"), "line 3: not NAME ROLE HASH [change=UNIXTIME]");
    assert_eq!(line3(&format!("bob boss {}", a.hash)), "line 3: \"boss\" is not viewer, moderator or admin");
    assert!(line3(&format!("bob Viewer {}", a.hash)).contains("\"Viewer\" is not"), "the file spells roles in lower case");
    assert_eq!(line3(&format!("bob viewer {} change=soon", a.hash)), "line 3: \"change=soon\" is not change=UNIXTIME");
    assert_eq!(line3(&format!("bob viewer {} note", a.hash)), "line 3: \"note\" is not change=UNIXTIME");
    assert_eq!(line3(&format!("bob viewer {} change=1 note", a.hash)), "line 3: \"note\": nothing may follow change=UNIXTIME");
    assert!(line3(&format!("bob viewer {} # a comment", a.hash)).starts_with("line 3: "), "no comments after an account");
    assert!(line3("bob viewer hunter2hunter2").starts_with("line 3: bob: hash: not a password hash"));
    assert!(line3(&format!("2bob viewer {}", a.hash)).starts_with("line 3: name \"2bob\": starts with a letter"));
    assert!(line3(&format!("owner admin {}", a.hash)).contains("owner token"));
    assert_eq!(line3(&format!("ALICE viewer {}", a.hash)), "line 3: \"ALICE\" is there twice (names are not case sensitive)");
    assert!(parse("").unwrap().is_empty());
}

#[test]
fn open_saves_and_loads_the_same_accounts() {
    let d = Dir::new("roundtrip");
    let path = d.0.join("users.txt");
    let users = Users::open(&path).unwrap();
    assert!(users.snapshot().is_empty(), "no file, no accounts");
    assert!(fs::read_to_string(&path).unwrap().starts_with("# motorhead-server web accounts"), "and the file is made at once");
    let (alice, mut bob) = (account("alice", Role::Admin, "alice's password"), account("bob", Role::Viewer, "bob's password"));
    bob.change = Some(1_795_000_000);
    users.edit(|l| {
        l.extend([alice.clone(), bob.clone()]);
        Ok(())
    })
    .unwrap();
    let back = load(&path).unwrap();
    assert_eq!(back.iter().map(|a| (&a.name, a.role, &a.hash, a.change)).collect::<Vec<_>>(), [(&alice.name, alice.role, &alice.hash, None), (&bob.name, bob.role, &bob.hash, bob.change)]);
    // a second start reads them back
    let again = Users::open(&path).unwrap();
    assert_eq!(again.find("BOB").map(|a| (a.role, a.change)), Some((Role::Viewer, Some(1_795_000_000))));
    // no temporary file is left behind
    let left: Vec<_> = fs::read_dir(&d.0).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["users.txt"]);
}

#[test]
fn the_file_holds_hashes_never_passwords() {
    let d = Dir::new("nopass");
    let users = Users::open(&d.0.join("users.txt")).unwrap();
    users.edit(|l| {
        l.push(account("carol", Role::Moderator, "carol-secret-1"));
        Ok(())
    })
    .unwrap();
    let text = fs::read_to_string(users.path()).unwrap();
    assert!(!text.contains("carol-secret-1") && text.contains("carol moderator $argon2id$"), "{text}");
}

#[cfg(unix)]
#[test]
fn only_the_servers_user_may_read_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let d = Dir::new("mode");
    let path = d.0.join("users.txt");
    // also when the file was there before with a looser mode
    fs::write(&path, "").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let _users = Users::open(&path).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn a_bad_file_is_an_error_not_an_empty_list() {
    let d = Dir::new("bad");
    let path = d.0.join("users.txt");
    fs::write(&path, "# x\nalice admin nonsense\n").unwrap();
    let e = Users::open(&path).err().unwrap();
    assert!(e.ends_with("users.txt: line 2: alice: hash: not a password hash (PHC string)"), "{e}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "# x\nalice admin nonsense\n", "the file is left as it was");
    // a folder where the file should be
    assert!(Users::open(&d.0).is_err());
    // and a folder that is not there cannot take the file
    assert!(Users::open(&d.0.join("no-such-folder").join("users.txt")).is_err());
}

#[test]
fn a_refused_or_failed_edit_changes_nothing() {
    let d = Dir::new("refused");
    let path = d.0.join("users.txt");
    let users = Users::open(&path).unwrap();
    users.edit(|l| {
        l.push(account("alice", Role::Admin, "alice's password"));
        Ok(())
    })
    .unwrap();
    let (file, before) = (fs::read_to_string(&path).unwrap(), users.snapshot());
    // the edit says no
    assert_eq!(users.edit(|l| { l.clear(); Err::<(), _>("no".into()) }), Err("no".into()));
    // a name twice, in another case
    let e = users.edit(|l| {
        l.push(account("Alice", Role::Viewer, "another password"));
        Ok(())
    });
    assert!(e.unwrap_err().contains("twice"));
    // a bad name, a bad hash
    assert!(users.edit(|l| { l.push(account("owner", Role::Admin, "x password x")); Ok(()) }).is_err());
    assert!(users.edit(|l| { l[0].hash = "plain text".into(); Ok(()) }).is_err());
    // what the edit refused and what the store refused stay apart
    #[derive(Debug, PartialEq)]
    enum Why {
        Mine,
        Store(String),
    }
    impl From<String> for Why {
        fn from(s: String) -> Why {
            Why::Store(s)
        }
    }
    assert_eq!(users.edit_or(|_| Err::<(), _>(Why::Mine)), Err(Why::Mine));
    assert!(matches!(users.edit_or(|l| { l.push(account("ALICE", Role::Viewer, "another password")); Ok::<(), Why>(()) }), Err(Why::Store(s)) if s.contains("twice")));
    // the file cannot be written: its folder is gone
    let gone = Users { path: d.0.join("gone").join("users.txt"), ..Users::open(&d.0.join("other.txt")).unwrap() };
    assert!(gone.edit(|l| { l.push(account("dave", Role::Viewer, "dave's password")); Ok(()) }).unwrap_err().starts_with("cannot write "));
    assert!(gone.snapshot().is_empty(), "the memory is as it was");
    assert_eq!((fs::read_to_string(&path).unwrap(), users.snapshot()), (file, before));
}

#[test]
fn generations_change_with_the_password_only() {
    let d = Dir::new("generation");
    let users = Users::open(&d.0.join("users.txt")).unwrap();
    users.edit(|l| {
        l.extend([account("alice", Role::Admin, "alice's password"), account("bob", Role::Viewer, "bob's password")]);
        Ok(())
    })
    .unwrap();
    let g = |name: &str| users.find(name).unwrap().generation;
    let (a0, b0) = (g("alice"), g("bob"));
    assert_ne!(a0, b0);
    // a new role, or an edit that tries to set it, keeps the generation (the role is read at every request)
    users.edit(|l| {
        l[1].role = Role::Moderator;
        l[1].generation = 999;
        Ok(())
    })
    .unwrap();
    assert_eq!((g("alice"), g("bob")), (a0, b0));
    // a new password is a new generation
    users.edit(|l| {
        l[1].hash = hasher().hash("bob's new password").unwrap();
        Ok(())
    })
    .unwrap();
    let b1 = g("bob");
    assert!(b1 != b0 && g("alice") == a0);
    // deleted and made again with the same hash text: still a new account
    let old = users.find("bob").unwrap();
    users.edit(|l| { l.retain(|a| !a.is("bob")); Ok(()) }).unwrap();
    users.edit(|l| { l.push(old.clone()); Ok(()) }).unwrap();
    assert!(g("bob") > b1);
    // and a restart gives everybody new ones, so no sign-in outlives the server
    let again = Users::open(users.path()).unwrap();
    assert!(again.snapshot().iter().all(|a| a.generation >= 1));
}

#[test]
fn edits_at_once_leave_a_whole_file_with_all_of_them() {
    let d = Dir::new("threads");
    let users = Arc::new(Users::open(&d.0.join("users.txt")).unwrap());
    let hash = hasher().hash("everybody's password").unwrap();
    let threads: Vec<_> = (0..2)
        .map(|t| {
            let (users, hash) = (Arc::clone(&users), hash.clone());
            std::thread::spawn(move || {
                for i in 0..25 {
                    users
                        .edit(|l| {
                            l.push(Account { name: format!("u{t}_{i}"), role: Role::Viewer, hash: hash.clone(), change: None, generation: 0 });
                            Ok(())
                        })
                        .unwrap();
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let on_disk = load(users.path()).unwrap();
    assert_eq!((on_disk.len(), users.snapshot().len()), (50, 50));
    let mut gens: Vec<u64> = users.snapshot().iter().map(|a| a.generation).collect();
    gens.sort();
    gens.dedup();
    assert_eq!(gens.len(), 50, "each a generation of its own");
}

/// How long one sign-in takes at the server's cost (#566: report it). `cargo test --release -p motor-net
/// live_hash_time -- --ignored --nocapture`
#[test]
#[ignore]
fn live_hash_time() {
    let h = Hasher::new(Cost::LIVE).unwrap();
    let hash = h.hash("a password to time").unwrap();
    let t = std::time::Instant::now();
    for _ in 0..10 {
        assert!(h.verify("a password to time", &hash));
    }
    println!("one Argon2id check at {:?}: {:?}", Cost::LIVE, t.elapsed() / 10);
}
