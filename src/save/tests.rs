//! Save files on the disk: writing over an old one, the `.bak` fallback,
//! broken files, slot names that would reach outside the folder.

use super::*;

fn folder(name: &str) -> Saves {
    let dir = std::env::temp_dir().join(format!("lumel-save-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Saves::new(dir, true)
}

fn save(coins: f64) -> Save {
    Save { game: "g".into(), version: 1, scene: "hub".into(), values: vec![("coins".into(), Saved::Num(coins))] }
}

fn coins(s: &Saves, slot: &str) -> Option<f64> {
    match s.read(slot).unwrap()?.values[0].1 {
        Saved::Num(x) => Some(x),
        _ => None,
    }
}

#[test]
fn a_new_save_keeps_the_old_one_as_its_backup() {
    let s = folder("bak");
    assert_eq!((s.has("a").unwrap(), s.read("a").unwrap()), (false, None));
    s.write("a", &save(1.0)).unwrap();
    assert!(!s.dir().join("a.save.bak").exists(), "nothing to keep the first time");
    s.write("a", &save(2.0)).unwrap();
    let bak = text::read(&std::fs::read_to_string(s.dir().join("a.save.bak")).unwrap()).unwrap();
    assert_eq!((coins(&s, "a"), bak.values[0].1.clone()), (Some(2.0), Saved::Num(1.0)));
    assert!(!s.dir().join("a.save.tmp").exists());
    assert_eq!(s.list(), ["a"]);
}

#[test]
fn a_broken_save_falls_back_to_its_backup_then_to_none_with_an_error() {
    let s = folder("broken");
    s.write("a", &save(1.0)).unwrap();
    s.write("a", &save(2.0)).unwrap();
    let file = s.dir().join("a.save");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("coins 2", "coins 7")).unwrap();
    assert_eq!(coins(&s, "a"), Some(1.0), "the check failed: the backup is read");
    std::fs::write(&file, &text[..20]).unwrap();
    assert_eq!(coins(&s, "a"), Some(1.0), "cut short: the backup again");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(coins(&s, "a"), Some(1.0), "the move to the new file never happened: the backup");
    assert!(s.has("a").unwrap() && s.list() == ["a"]);
    std::fs::write(s.dir().join("a.save.bak"), [0xff, 0xfe, 0]).unwrap();
    let e = s.read("a").unwrap_err();
    assert!(e.contains("broken") && e.contains("no save"), "{e}");
    std::fs::write(&file, "lumel save 1\n").unwrap();
    assert!(s.read("a").is_err(), "both broken");
}

#[test]
fn a_slot_can_never_name_a_path() {
    let s = folder("slots");
    for bad in ["../x", "..\\x", "a/b", "C:x", "", "con", "NUL", "com1", "a.b", "a b", &"x".repeat(65)] {
        assert!(check_slot(bad).is_err(), "{bad:?}");
        assert!(s.write(bad, &save(1.0)).is_err() && s.read(bad).is_err() && s.delete(bad).is_err(), "{bad:?}");
    }
    assert!(!s.dir().exists(), "nothing was written anywhere");
    for good in ["slot1", "auto-save", "A_b-9", &"x".repeat(64)] {
        assert!(check_slot(good).is_ok(), "{good}");
    }
}

#[test]
fn delete_removes_the_file_and_its_backup() {
    let s = folder("delete");
    s.write("a", &save(1.0)).unwrap();
    s.write("a", &save(2.0)).unwrap();
    s.write("b", &save(3.0)).unwrap();
    assert_eq!(s.list(), ["a", "b"]);
    assert!(s.delete("a").unwrap());
    assert!(!s.delete("a").unwrap(), "gone already");
    assert_eq!((s.list(), s.read("a").unwrap()), (vec!["b".to_string()], None));
}
