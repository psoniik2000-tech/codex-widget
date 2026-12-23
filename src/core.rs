use crate::profile::{identity, info};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const APP_QUALIFIER: &str = "com";
const APP_ORGANIZATION: &str = "CodexTools";
const APP_NAME: &str = "CodexSwitcher";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    pub used: Option<f64>,
    pub limit: Option<f64>,
    pub reset_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SubscriptionSnapshot {
    pub five_hour: Option<QuotaSnapshot>,
    pub weekly: Option<QuotaSnapshot>,
    pub expires_at: Option<String>,
    pub fetched_at: Option<String>,
    pub source: Option<String>,
}

impl SubscriptionSnapshot {
    pub fn is_empty(&self) -> bool {
        self.five_hour.is_none() && self.weekly.is_none() && self.expires_at.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub config_path: PathBuf,
    pub auth_path: PathBuf,
    pub subscription_snapshot_path: Option<PathBuf>,
    pub subscription: Option<SubscriptionSnapshot>,
    pub imported_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestartSettings {
    pub enabled: bool,
    pub process_name: String,
    pub launch_program: String,
    pub launch_args: Vec<String>,
}

impl Default for RestartSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            process_name: "codex.exe".to_string(),
            launch_program: "codex".to_string(),
            launch_args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub accounts: Vec<Account>,
    pub active_config_path: PathBuf,
    pub active_auth_path: PathBuf,
    pub backup_dir: PathBuf,
    pub restart: RestartSettings,
    pub dark_mode: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        let home = directories::BaseDirs::new()
            .and_then(|d| d.home_dir().to_path_buf().into())
            .unwrap_or_else(|| PathBuf::from("."));
        let codex_dir = home.join(".codex");
        let app_dir = default_app_dir();
        Self {
            accounts: Vec::new(),
            active_config_path: codex_dir.join("config.toml"),
            active_auth_path: codex_dir.join("auth.json"),
            backup_dir: app_dir.join("backups"),
            restart: RestartSettings::default(),
            dark_mode: true,
        }
    }
}

pub fn default_app_dir() -> PathBuf {
    ProjectDirs::from(APP_QUALIFIER, APP_ORGANIZATION, APP_NAME)
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".codex-switcher"))
}

pub fn settings_path() -> PathBuf {
    default_app_dir().join("settings.toml")
}

impl AppSettings {
    pub fn load() -> Result<Self> {
        let path = settings_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(&path)
            .with_context(|| format!("Не удалось прочитать {}", path.display()))?;
        let mut settings: Self =
            toml::from_str(&text).context("Файл настроек имеет неверный формат")?;
        settings.deduplicate_accounts();
        Ok(settings)
    }

    pub fn save(&self) -> Result<()> {
        #[cfg(test)]
        let path = self.backup_dir.parent().unwrap().join("settings.toml");
        #[cfg(not(test))]
        let path = settings_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).context("Не удалось сериализовать настройки")?;
        atomic_write(&path, text.as_bytes())
    }

    pub fn import_account(
        &mut self,
        name: &str,
        config: &Path,
        auth: &Path,
        snapshot: Option<&Path>,
    ) -> Result<Account> {
        validate_file(config, "config.toml")?;
        validate_file(auth, "auth.json")?;
        validate_pair(config, auth)?;
        let key = identity(auth);
        if let Some(existing) = self.accounts.iter().find(|a| {
            key.is_some() && identity(&a.auth_path) == key
                || same_file(&a.auth_path, auth).unwrap_or(false)
        }) {
            return Ok(existing.clone());
        }
        let mut normalized_name = name.trim().to_string();
        if normalized_name.is_empty() {
            normalized_name = info(config, auth).name
        }
        if normalized_name.is_empty() {
            normalized_name = format!("Аккаунт {}", self.accounts.len() + 1)
        }
        if let Some(p) = snapshot {
            load_subscription_snapshot(p)?;
        }
        let id = format!("account-{}", timestamp_id());
        #[cfg(not(test))]
        let store = default_app_dir().join("accounts");
        #[cfg(test)]
        let store = self
            .backup_dir
            .parent()
            .context("Нет папки данных")?
            .join("accounts");
        let mut account_dir = store.join(&id);
        let mut suffix = 2u32;
        while account_dir.exists() {
            account_dir = store.join(format!("{id}-{suffix}"));
            suffix += 1;
        }
        fs::create_dir_all(&account_dir)?;
        let config_path = account_dir.join("config.toml");
        let auth_path = account_dir.join("auth.json");
        fs::copy(config, &config_path)
            .with_context(|| format!("Не удалось импортировать {}", config.display()))?;
        fs::copy(auth, &auth_path)
            .with_context(|| format!("Не удалось импортировать {}", auth.display()))?;
        let snapshot_path = if let Some(path) = snapshot {
            validate_file(path, "subscription.json")?;
            let target = account_dir.join("subscription.json");
            fs::copy(path, &target)?;
            Some(target)
        } else {
            None
        };
        let subscription = snapshot_path
            .as_deref()
            .and_then(|path| load_subscription_snapshot(path).ok());
        let account = Account {
            id: account_dir
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            name: normalized_name,
            config_path,
            auth_path,
            subscription_snapshot_path: snapshot_path,
            subscription,
            imported_at: Utc::now(),
        };
        self.accounts.push(account.clone());
        Ok(account)
    }

    /// Remove duplicate account records left by repeated imports.
    pub fn deduplicate_accounts(&mut self) {
        let mut unique: Vec<Account> = Vec::with_capacity(self.accounts.len());
        for account in self.accounts.drain(..) {
            let duplicate = unique.iter().any(|kept| {
                same_file(&kept.config_path, &account.config_path).unwrap_or(false)
                    && same_file(&kept.auth_path, &account.auth_path).unwrap_or(false)
            });
            if !duplicate {
                unique.push(account);
            }
        }
        self.accounts = unique;
    }

    pub fn save_current_account(&mut self) -> Result<Account> {
        self.import_account(
            "",
            &self.active_config_path.clone(),
            &self.active_auth_path.clone(),
            None,
        )
    }
    pub fn current_account_id(&self) -> Option<String> {
        let key = identity(&self.active_auth_path)?;
        self.accounts
            .iter()
            .find(|a| identity(&a.auth_path).as_ref() == Some(&key))
            .map(|a| a.id.clone())
    }
    pub fn update_account_from_current(&self, id: &str) -> Result<()> {
        anyhow::ensure!(
            self.current_account_id().as_deref() == Some(id),
            "Войдите в нужный аккаунт в Codex"
        );
        let a = self.accounts.iter().find(|a| a.id == id).unwrap();
        validate_pair(&self.active_config_path, &self.active_auth_path)?;
        let old = fs::read(&a.config_path)?;
        atomic_replace(&self.active_config_path, &a.config_path)?;
        if let Err(e) = atomic_replace(&self.active_auth_path, &a.auth_path) {
            atomic_write(&a.config_path, &old)?;
            return Err(e);
        }
        Ok(())
    }
    pub fn rename_account(&mut self, id: &str, new_name: &str) -> Result<()> {
        let name = new_name.trim();
        if name.is_empty() {
            return Err(anyhow!("Название аккаунта не может быть пустым"));
        }
        let account = self
            .accounts
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| anyhow!("Аккаунт не найден"))?;
        account.name = name.to_string();
        Ok(())
    }

    pub fn remove_account(&mut self, id: &str) -> Result<()> {
        let index = self
            .accounts
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| anyhow!("Аккаунт не найден"))?;
        let a = &self.accounts[index];
        let root = default_app_dir().join("accounts").canonicalize()?;
        let dir = a
            .config_path
            .parent()
            .context("Нет папки")?
            .canonicalize()?;
        anyhow::ensure!(
            dir.parent() == Some(root.as_path())
                && dir.join("auth.json") == a.auth_path.canonicalize()?,
            "Проверьте путь профиля"
        );
        for path in [&self.active_auth_path, &self.active_config_path] {
            anyhow::ensure!(
                !path.canonicalize().is_ok_and(|p| p.starts_with(&dir)),
                "Это рабочая папка Codex"
            )
        }
        let mut next = self.clone();
        next.accounts.remove(index);
        next.save()?;
        *self = next;
        for f in ["config.toml", "auth.json", "subscription.json"] {
            let p = dir.join(f);
            if p.is_file() {
                fs::remove_file(p)?
            }
        }
        let _ = fs::remove_dir(dir);
        Ok(())
    }

    pub fn switch_account(&self, account: &Account) -> Result<SwitchResult> {
        anyhow::ensure!(!self.pending(), "Сначала завершите вход");
        validate_file(&account.config_path, "config.toml")?;
        validate_file(&account.auth_path, "auth.json")?;
        // Codex keeps interface and feature switches in config.toml. Save the
        // currently active file back to its profile before loading another one.
        // Otherwise a setting changed in Codex disappears on the next return.
        self.save_current_config()?;
        // Keep the lock beside the configured backup directory. This makes the
        // operation testable with an isolated temporary settings directory and
        // avoids requiring write access to the process user's profile merely
        // to acquire a per-app lock.
        let lock_root = self.backup_dir.parent().unwrap_or_else(|| Path::new("."));
        let _lock = LockGuard::acquire(&lock_root.join("switch.lock"))?;
        fs::create_dir_all(&self.backup_dir)?;
        let backup_dir = self.backup_dir.join(timestamp_id());
        fs::create_dir_all(&backup_dir)?;
        let mut backed_up = Vec::new();
        for target in [&self.active_config_path, &self.active_auth_path] {
            if target.exists() {
                let backup = backup_dir.join(target.file_name().unwrap_or_default());
                fs::copy(target, &backup)?;
                backed_up.push(backup);
            }
        }
        validate_pair(&account.config_path, &account.auth_path)?;
        if self.restart.enabled {
            crate::desktop::stop().context("Не удалось закрыть Codex. Файлы не изменены")?;
        }
        let swapped = (|| -> Result<()> {
            atomic_replace(&account.config_path, &self.active_config_path)?;
            atomic_replace(&account.auth_path, &self.active_auth_path)?;
            anyhow::ensure!(
                same_file(&account.config_path, &self.active_config_path)?
                    && same_file(&account.auth_path, &self.active_auth_path)?,
                "Ошибка проверки файлов"
            );
            Ok(())
        })();
        if let Err(e) = swapped {
            for target in [&self.active_config_path, &self.active_auth_path] {
                let old = backup_dir.join(target.file_name().unwrap());
                if old.exists() {
                    atomic_replace(&old, target)?
                } else if target.is_file() {
                    fs::remove_file(target)?
                }
            }
            if self.restart.enabled {
                let _ = crate::desktop::start();
            }
            return Err(e);
        }
        let restart_warning = if self.restart.enabled {
            crate::desktop::start().err().map(|e| e.to_string())
        } else {
            None
        };
        let restarted = self.restart.enabled && restart_warning.is_none();
        Ok(SwitchResult {
            backup_dir,
            restarted,
            restart_warning,
            backed_up,
        })
    }

    fn save_current_config(&self) -> Result<()> {
        let Some(id) = self.current_account_id() else {
            return Ok(());
        };
        let Some(account) = self.accounts.iter().find(|a| a.id == id) else {
            return Ok(());
        };
        if !same_file(&self.active_config_path, &account.config_path).unwrap_or(false) {
            atomic_replace(&self.active_config_path, &account.config_path)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct SwitchResult {
    pub backup_dir: PathBuf,
    pub restarted: bool,
    pub restart_warning: Option<String>,
    pub backed_up: Vec<PathBuf>,
}

fn validate_file(path: &Path, label: &str) -> Result<()> {
    if !path.is_file() {
        return Err(anyhow!("{} не найден: {}", label, path.display()));
    }
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    replace_path(&tmp, path)
}

fn atomic_replace(source: &Path, target: &Path) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = target.with_extension(format!("codex-switching-{}", std::process::id()));
    fs::copy(source, &temp)?;
    let file = OpenOptions::new().read(true).write(true).open(&temp)?;
    file.sync_all()?;
    drop(file);
    replace_path(&temp, target)
}

fn replace_path(from: &Path, to: &Path) -> Result<()> {
    fs::rename(from, to)?;
    Ok(())
}
fn validate_pair(config: &Path, auth: &Path) -> Result<()> {
    anyhow::ensure!(
        fs::read_to_string(config)?.parse::<toml::Table>().is_ok(),
        "Неверный config.toml"
    );
    anyhow::ensure!(identity(auth).is_some(), "Нет данных входа в auth.json");
    Ok(())
}
fn same_file(a: &Path, b: &Path) -> Result<bool> {
    let a_hash = file_hash(a)?;
    let b_hash = file_hash(b)?;
    Ok(a_hash == b_hash)
}

fn file_hash(path: &Path) -> Result<[u8; 32]> {
    let bytes = fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    Ok(hasher.finalize().into())
}

struct LockGuard {
    path: PathBuf,
    _file: File,
}

impl LockGuard {
    fn acquire(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|_| anyhow!("Другое переключение уже выполняется"))?;
        Ok(Self {
            path: path.to_path_buf(),
            _file: file,
        })
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn timestamp_id() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string()
}

pub fn load_subscription_snapshot(path: &Path) -> Result<SubscriptionSnapshot> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("Не удалось прочитать snapshot: {}", path.display()))?;
    let value: Value =
        serde_json::from_str(&text).context("subscription.json имеет неверный JSON")?;
    let five = find_object(
        &value,
        &[
            "five_hour",
            "fiveHour",
            "five_hour_limit",
            "fiveHourLimit",
            "5h",
        ],
    )
    .and_then(parse_quota);
    let weekly = find_object(&value, &["weekly", "week", "weekly_limit", "weeklyLimit"])
        .and_then(parse_quota);
    let expires_at = find_scalar_string(
        &value,
        &[
            "expires_at",
            "expiresAt",
            "subscription_end",
            "subscriptionEnd",
            "valid_until",
            "validUntil",
        ],
    );
    Ok(SubscriptionSnapshot {
        five_hour: five,
        weekly,
        expires_at,
        fetched_at: find_scalar_string(
            &value,
            &["fetched_at", "fetchedAt", "updated_at", "updatedAt"],
        ),
        source: Some(path.display().to_string()),
    })
}

fn parse_quota(value: &Value) -> Option<QuotaSnapshot> {
    let used = number_at(value, &["used", "consumed", "usage"]);
    let limit = number_at(value, &["limit", "total", "max", "quota"]);
    let reset_at = find_scalar_string(value, &["reset_at", "resetAt", "resets_at", "resetsAt"]);
    if used.is_none() && limit.is_none() && reset_at.is_none() {
        None
    } else {
        Some(QuotaSnapshot {
            used,
            limit,
            reset_at,
        })
    }
}

fn number_at(value: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(v) = value.get(*key).and_then(Value::as_f64) {
            return Some(v);
        }
        if let Some(v) = value
            .get(*key)
            .and_then(Value::as_str)
            .and_then(|s| s.parse().ok())
        {
            return Some(v);
        }
    }
    None
}

fn find_object<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    if let Some(object) = value.as_object() {
        for key in keys {
            if let Some(found) = object.get(*key) {
                return Some(found);
            }
        }
        for child in object.values() {
            if let Some(found) = find_object(child, keys) {
                return Some(found);
            }
        }
    } else if let Some(array) = value.as_array() {
        for child in array {
            if let Some(found) = find_object(child, keys) {
                return Some(found);
            }
        }
    }
    None
}

fn find_scalar_string(value: &Value, keys: &[&str]) -> Option<String> {
    if let Some(object) = value.as_object() {
        for key in keys {
            if let Some(found) = object.get(*key) {
                if let Some(s) = found.as_str() {
                    return Some(s.to_string());
                }
                if found.is_number() {
                    return Some(found.to_string());
                }
            }
        }
        for child in object.values() {
            if let Some(found) = find_scalar_string(child, keys) {
                return Some(found);
            }
        }
    } else if let Some(array) = value.as_array() {
        for child in array {
            if let Some(found) = find_scalar_string(child, keys) {
                return Some(found);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn replaces_files_and_creates_backup() {
        let dir = tempdir().unwrap();
        let account_dir = dir.path().join("account");
        fs::create_dir_all(&account_dir).unwrap();
        let source_config = account_dir.join("config.toml");
        let source_auth = account_dir.join("auth.json");
        fs::write(&source_config, b"profile = 'one'\n").unwrap();
        fs::write(&source_auth, br#"{"OPENAI_API_KEY":"test"}"#).unwrap();
        let active_config = dir.path().join("active-config.toml");
        let active_auth = dir.path().join("active-auth.json");
        fs::write(&active_config, b"old").unwrap();
        fs::write(&active_auth, b"old-auth").unwrap();
        let account = Account {
            id: "one".into(),
            name: "One".into(),
            config_path: source_config,
            auth_path: source_auth,
            subscription_snapshot_path: None,
            subscription: None,
            imported_at: Utc::now(),
        };
        let settings = AppSettings {
            accounts: vec![account.clone()],
            active_config_path: active_config.clone(),
            active_auth_path: active_auth.clone(),
            backup_dir: dir.path().join("backups"),
            restart: RestartSettings {
                enabled: false,
                ..Default::default()
            },
            dark_mode: false,
        };
        let result = settings.switch_account(&account).unwrap();
        assert!(result.backup_dir.exists());
        assert_eq!(fs::read(active_config).unwrap(), b"profile = 'one'\n");
        assert_eq!(
            fs::read(active_auth).unwrap(),
            br#"{"OPENAI_API_KEY":"test"}"#
        );
    }

    #[test]
    fn parses_subscription_aliases() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("subscription.json");
        fs::write(&path, br#"{"usage":{"fiveHour":{"used":12,"limit":40},"weekly":{"used":20,"limit":200}},"expiresAt":"2030-01-01"}"#).unwrap();
        let snapshot = load_subscription_snapshot(&path).unwrap();
        assert_eq!(snapshot.five_hour.unwrap().limit, Some(40.0));
        assert_eq!(snapshot.weekly.unwrap().used, Some(20.0));
        assert_eq!(snapshot.expires_at.as_deref(), Some("2030-01-01"));
    }
}
#[cfg(test)]
mod session_tests {
    use super::*;
    #[test]
    fn rotated_session_and_new_config_do_not_duplicate() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let mut s = AppSettings {
            active_config_path: d.join("config.toml"),
            active_auth_path: d.join("auth.json"),
            ..Default::default()
        };
        let a = Account {
            id: "user".into(),
            name: "Example".into(),
            config_path: d.join("old.toml"),
            auth_path: d.join("old.json"),
            subscription_snapshot_path: None,
            subscription: None,
            imported_at: Utc::now(),
        };
        fs::write(&a.config_path, "model='old'").unwrap();
        fs::write(
            &a.auth_path,
            r#"{"tokens":{"account_id":"A","access_token":"old"}}"#,
        )
        .unwrap();
        fs::write(&s.active_config_path, "model='new'").unwrap();
        fs::write(
            &s.active_auth_path,
            r#"{"tokens":{"account_id":"A","access_token":"new"}}"#,
        )
        .unwrap();
        s.accounts.push(a.clone());
        assert_eq!(s.current_account_id().as_deref(), Some("user"));
        s.save_current_account().unwrap();
        assert_eq!(s.accounts.len(), 1);
        s.update_account_from_current("user").unwrap();
        assert!(same_file(&a.auth_path, &s.active_auth_path).unwrap());
        assert!(same_file(&a.config_path, &s.active_config_path).unwrap());
        fs::write(
            &s.active_auth_path,
            r#"{"tokens":{"account_id":"B","access_token":"other"}}"#,
        )
        .unwrap();
        assert!(s.update_account_from_current("user").is_err());
        assert!(!same_file(&a.auth_path, &s.active_auth_path).unwrap());
    }
    #[test]
    fn provider_name_only_from_selected_provider() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let c = d.join("config.toml");
        let a = d.join("auth.json");
        fs::write(&c,"model_provider='b'\n[model_providers.a]\nname='wrong'\n[model_providers.b]\nname='right'").unwrap();
        fs::write(&a, r#"{"OPENAI_API_KEY":"test"}"#).unwrap();
        assert_eq!(info(&c, &a).name, "right");
    }
}

#[path = "login.rs"]
mod login;
