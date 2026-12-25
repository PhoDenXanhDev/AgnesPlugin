use std::ffi::CStr;

use super::*;

pub(super) const LIBNATIVE: &CStr =
    c"E:\\SteamLibrary\\steamapps\\common\\UmamusumePrettyDerby\\UmamusumePrettyDerby_Data\\Plugins\\x86_64\\libnative.dll";

const PASS: &str = "correct horse";

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Option<Self> {
        if !std::path::Path::new(LIBNATIVE.to_str().unwrap()).is_file() {
            eprintln!("skipped: the PC game is not installed");
            return None;
        }
        let path = std::env::temp_dir().join(format!("agnes-vault-{}-{name}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Some(Self(path))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn accounts_survive_a_lock_and_stay_encrypted() {
    let Some(temp) = Temp::new("roundtrip") else { return };
    let mut vault = Vault::new(temp.0.clone());
    assert!(!vault.exists());
    vault.create(PASS).unwrap();
    assert!(vault.create(PASS).unwrap_err().contains("already exists"));
    vault.add("Main", "123 456-789", "first-secret").unwrap();
    vault.add("", "987654321", "second-secret").unwrap();
    assert_eq!(vault.add("x", "123456789", "p").unwrap_err(), DUPLICATE);

    vault.lock();
    assert!(!vault.unlocked() && vault.accounts().is_empty());
    assert_eq!(vault.add("x", "111111111", "p").unwrap_err(), LOCKED);
    assert_eq!(vault.unlock("wrong horse").unwrap_err(), "Wrong passphrase.");
    assert!(!vault.unlocked());

    let file = std::fs::read(&temp.0).unwrap();
    for text in ["SQLite format", "123456789", "first-secret", "Main", PASS] {
        assert!(!file.windows(text.len()).any(|w| w == text.as_bytes()), "{text} is readable in the file");
    }

    vault.unlock(PASS).unwrap();
    let titles: Vec<String> = vault.accounts().iter().map(Account::title).collect();
    assert_eq!(titles, ["Main", "******321"]);
    let id = vault.find("123456789").unwrap().id;
    assert_eq!(vault.secret(id).unwrap(), ("123456789".to_owned(), "first-secret".to_owned()));
}

#[test]
fn accounts_can_be_edited_and_removed() {
    let Some(temp) = Temp::new("edit") else { return };
    let mut vault = Vault::new(temp.0.clone());
    vault.create(PASS).unwrap();
    vault.add("A", "111111111", "pass-a").unwrap();
    vault.add("B", "222222222", "pass-b").unwrap();
    let (a, b) = (vault.accounts()[0].id, vault.accounts()[1].id);

    vault.update(a, "A2", "333333333", "").unwrap();
    assert_eq!(vault.secret(a).unwrap(), ("333333333".to_owned(), "pass-a".to_owned()));
    vault.update(a, "A2", "333333333", "it's; new").unwrap();
    assert_eq!(vault.update(a, "A2", "222222222", "").unwrap_err(), DUPLICATE);

    vault.delete(b).unwrap();
    assert!(vault.secret(b).is_err());
    vault.unlock(PASS).unwrap();
    assert_eq!(vault.accounts(), [Account { id: a, label: "A2".into(), trainer_id: "333333333".into() }]);
    assert_eq!(vault.secret(a).unwrap().1, "it's; new");

    vault.reset().unwrap();
    assert!(!vault.exists() && !vault.unlocked());
    vault.reset().unwrap();
}

#[test]
fn a_file_that_is_no_vault_is_kept_and_refused() {
    let Some(temp) = Temp::new("damaged") else { return };
    std::fs::write(&temp.0, vec![7u8; 8192]).unwrap();
    let mut vault = Vault::new(temp.0.clone());
    assert!(vault.unlock(PASS).is_err());
    assert!(vault.create(PASS).is_err());
    assert_eq!(std::fs::read(&temp.0).unwrap(), vec![7u8; 8192]);
}

#[test]
fn input_is_checked() {
    assert_eq!(clean_trainer_id(" 123 456 789 ").unwrap(), "123456789");
    for bad in ["", "12345", "12345678901234567", "12345678a"] {
        assert!(clean_trainer_id(bad).is_err(), "{bad}");
    }
    assert!(clean_label(&"x".repeat(65)).is_err());
    assert!(check_password("").is_err() && check_password(&"x".repeat(65)).is_err());
    assert!(Vault::new(PathBuf::from("unused.db")).create("short").is_err());
    assert_eq!(mask("123456789"), "******789");
    assert_eq!(mask(""), "");
}
