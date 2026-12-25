mod sqlite;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use sqlite::{Arg, Db, Lib};

const MIN_PASSPHRASE: usize = 8;
const MAX_ACCOUNTS: usize = 200;
const MAX_LABEL: usize = 64;
const MAX_PASSWORD: usize = 64;
const CIPHER: [&std::ffi::CStr; 2] = [c"PRAGMA cipher = 'chacha20'", c"PRAGMA kdf_iter = 600000"];
const PLAIN_HEADER: &[u8] = b"SQLite format 3\0";

const DAMAGED: &str = "The account vault file is damaged.";
const LOCKED: &str = "The account vault is locked.";
const DUPLICATE: &str = "This trainer ID is already in the vault.";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Account {
    pub(crate) id: i64,
    pub(crate) label: String,
    pub(crate) trainer_id: String,
}

impl Account {
    pub(crate) fn title(&self) -> String {
        if self.label.is_empty() {
            mask(&self.trainer_id)
        } else {
            self.label.clone()
        }
    }
}

pub(crate) struct Vault {
    path: PathBuf,
    db: Option<Db>,
    accounts: Vec<Account>,
}

pub(crate) fn wipe(s: &mut String) {
    unsafe { s.as_bytes_mut().fill(0) };
    s.clear();
}

pub(crate) fn mask(id: &str) -> String {
    let keep = id.len().min(3);
    format!("{}{}", "*".repeat(id.len() - keep), &id[id.len() - keep..])
}

fn failed(code: i32) -> String {
    match code {
        sqlite::NOT_A_DB | 11 => DAMAGED.to_owned(),
        _ => format!("The account vault could not be used (SQLite error {code})."),
    }
}

fn clean_trainer_id(text: &str) -> Result<String, String> {
    let id: String = text.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if !(6..=16).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Trainer ID must be 6 to 16 digits.".to_owned());
    }
    Ok(id)
}

fn clean_label(text: &str) -> Result<String, String> {
    let label = text.trim();
    if label.chars().count() > MAX_LABEL {
        return Err(format!("Name must be at most {MAX_LABEL} characters."));
    }
    Ok(label.to_owned())
}

fn check_password(password: &str) -> Result<(), String> {
    if password.is_empty() {
        return Err("Password is required.".to_owned());
    }
    if password.chars().count() > MAX_PASSWORD {
        return Err(format!("Password must be at most {MAX_PASSWORD} characters."));
    }
    Ok(())
}

impl Vault {
    pub(crate) const fn new(path: PathBuf) -> Self {
        Self { path, db: None, accounts: Vec::new() }
    }

    pub(crate) fn exists(&self) -> bool {
        self.path.is_file()
    }

    pub(crate) fn unlocked(&self) -> bool {
        self.db.is_some()
    }

    pub(crate) fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    pub(crate) fn lock(&mut self) {
        self.db = None;
        self.accounts.clear();
    }

    fn connect(&self, passphrase: &str, create: bool) -> Result<Db, String> {
        let db = Db::open(Lib::load()?, &self.path, create).map_err(failed)?;
        for pragma in CIPHER {
            db.exec(pragma).map_err(failed)?;
        }
        db.key(passphrase).map_err(failed)?;
        db.exec(c"PRAGMA temp_store = MEMORY").map_err(failed)?;
        Ok(db)
    }

    pub(crate) fn create(&mut self, passphrase: &str) -> Result<(), String> {
        if passphrase.chars().count() < MIN_PASSPHRASE {
            return Err(format!("Passphrase must be at least {MIN_PASSPHRASE} characters."));
        }
        if self.exists() {
            return Err("An account vault already exists. Unlock it or delete it first.".to_owned());
        }
        match self.create_file(passphrase) {
            Ok(db) => {
                self.accounts.clear();
                self.db = Some(db);
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::remove_file(&self.path);
                Err(e)
            }
        }
    }

    fn create_file(&self, passphrase: &str) -> Result<Db, String> {
        let db = self.connect(passphrase, true)?;
        for sql in [
            c"PRAGMA secure_delete = ON",
            c"BEGIN",
            c"CREATE TABLE accounts (id INTEGER PRIMARY KEY AUTOINCREMENT, label TEXT NOT NULL, \
              trainer_id TEXT NOT NULL UNIQUE, password TEXT NOT NULL, added_at INTEGER NOT NULL)",
            c"PRAGMA user_version = 1",
            c"COMMIT",
        ] {
            db.exec(sql).map_err(failed)?;
        }
        let file = std::fs::read(&self.path).map_err(|e| format!("The account vault could not be read back ({e})."))?;
        if file.len() < PLAIN_HEADER.len() || file.starts_with(PLAIN_HEADER) {
            return Err("The game's SQLite did not encrypt the vault: nothing was saved.".to_owned());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(db)
    }

    pub(crate) fn unlock(&mut self, passphrase: &str) -> Result<(), String> {
        if passphrase.is_empty() {
            return Err("Enter the passphrase.".to_owned());
        }
        if !self.exists() {
            return Err("No account vault yet. Create one first.".to_owned());
        }
        self.lock();
        let db = self.connect(passphrase, false)?;
        let mut version = 0;
        db.query(c"PRAGMA user_version", &[], |row| version = row.int(0)).map_err(|code| match code {
            sqlite::NOT_A_DB => "Wrong passphrase.".to_owned(),
            _ => failed(code),
        })?;
        if version != 1 {
            return Err("The account vault file is damaged or from a newer version.".to_owned());
        }
        db.exec(c"PRAGMA secure_delete = ON").map_err(failed)?;
        let mut accounts = Vec::new();
        db.query(c"SELECT id, label, trainer_id FROM accounts ORDER BY added_at, id", &[], |row| {
            accounts.push(Account { id: row.int(0), label: row.text(1), trainer_id: row.text(2) });
        })
        .map_err(failed)?;
        self.accounts = accounts;
        self.db = Some(db);
        Ok(())
    }

    pub(crate) fn reset(&mut self) -> Result<(), String> {
        self.lock();
        let mut journal = self.path.clone().into_os_string();
        journal.push("-journal");
        for path in [self.path.clone(), journal.into()] {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("The account vault could not be deleted ({e})."));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn db(&self) -> Result<&Db, String> {
        self.db.as_ref().ok_or_else(|| LOCKED.to_owned())
    }

    pub(crate) fn find(&self, trainer_id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.trainer_id == trainer_id)
    }

    fn index(&self, id: i64) -> Result<usize, String> {
        self.accounts.iter().position(|a| a.id == id).ok_or_else(|| "No such account in the vault.".to_owned())
    }

    pub(crate) fn add(&mut self, label: &str, trainer_id: &str, password: &str) -> Result<(), String> {
        let (label, trainer_id) = (clean_label(label)?, clean_trainer_id(trainer_id)?);
        check_password(password)?;
        let db = self.db()?;
        if self.find(&trainer_id).is_some() {
            return Err(DUPLICATE.to_owned());
        }
        if self.accounts.len() >= MAX_ACCOUNTS {
            return Err(format!("The vault holds at most {MAX_ACCOUNTS} accounts."));
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let mut id = 0;
        db.query(
            c"INSERT INTO accounts (label, trainer_id, password, added_at) VALUES (?, ?, ?, ?)",
            &[Arg::Text(&label), Arg::Text(&trainer_id), Arg::Text(password), Arg::Int(now)],
            |_| {},
        )
        .and_then(|()| db.query(c"SELECT last_insert_rowid()", &[], |row| id = row.int(0)))
        .map_err(failed)?;
        self.accounts.push(Account { id, label, trainer_id });
        Ok(())
    }

    pub(crate) fn update(&mut self, id: i64, label: &str, trainer_id: &str, password: &str) -> Result<(), String> {
        let (label, trainer_id) = (clean_label(label)?, clean_trainer_id(trainer_id)?);
        let db = self.db()?;
        let index = self.index(id)?;
        if self.find(&trainer_id).is_some_and(|a| a.id != id) {
            return Err(DUPLICATE.to_owned());
        }
        if password.is_empty() {
            db.query(
                c"UPDATE accounts SET label = ?, trainer_id = ? WHERE id = ?",
                &[Arg::Text(&label), Arg::Text(&trainer_id), Arg::Int(id)],
                |_| {},
            )
        } else {
            check_password(password)?;
            db.query(
                c"UPDATE accounts SET label = ?, trainer_id = ?, password = ? WHERE id = ?",
                &[Arg::Text(&label), Arg::Text(&trainer_id), Arg::Text(password), Arg::Int(id)],
                |_| {},
            )
        }
        .map_err(failed)?;
        self.accounts[index] = Account { id, label, trainer_id };
        Ok(())
    }

    pub(crate) fn delete(&mut self, id: i64) -> Result<(), String> {
        let index = self.index(id)?;
        self.db()?
            .query(c"DELETE FROM accounts WHERE id = ?", &[Arg::Int(id)], |_| {})
            .map_err(failed)?;
        self.accounts.remove(index);
        Ok(())
    }

    pub(crate) fn secret(&self, id: i64) -> Result<(String, String), String> {
        let trainer_id = self.accounts[self.index(id)?].trainer_id.clone();
        let mut password = String::new();
        self.db()?
            .query(c"SELECT password FROM accounts WHERE id = ?", &[Arg::Int(id)], |row| password = row.text(0))
            .map_err(failed)?;
        if password.is_empty() {
            return Err(DAMAGED.to_owned());
        }
        Ok((trainer_id, password))
    }
}

#[cfg(test)]
mod tests;
