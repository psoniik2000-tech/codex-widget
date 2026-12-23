use super::*;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;
#[derive(Serialize, Deserialize)]
struct Pending {
    stamp: u128,
    config: bool,
    auth: bool,
    ready: bool,
}
impl AppSettings {
    fn marker(&self) -> PathBuf {
        self.backup_dir.join("login.json")
    }
    pub fn pending(&self) -> bool {
        self.marker().exists()
    }
    fn snapshot(&self) -> Result<Pending> {
        anyhow::ensure!(!self.pending(), "Вход уже начат");
        let mut p = Pending {
            stamp: timestamp_id().parse()?,
            config: self.active_config_path.try_exists()?,
            auth: self.active_auth_path.try_exists()?,
            ready: false,
        };
        let dir = self.backup_dir.join(p.stamp.to_string());
        fs::create_dir_all(&self.backup_dir)?;
        fs::create_dir(&dir)?;
        for (has, src, name) in [
            (p.config, &self.active_config_path, "config.toml"),
            (p.auth, &self.active_auth_path, "auth.json"),
        ] {
            if has {
                let dst = dir.join(name);
                atomic_replace(src, &dst)?;
                anyhow::ensure!(same_file(src, &dst)?, "Ошибка резервного копирования");
            }
        }
        atomic_write(&self.marker(), &serde_json::to_vec(&p)?)?;
        fs::create_dir_all(
            self.active_config_path
                .parent()
                .context("Нет рабочей папки")?,
        )?;
        atomic_write(
            &self.active_config_path,
            b"cli_auth_credentials_store = \"file\"\n",
        )?;
        if p.auth {
            fs::remove_file(&self.active_auth_path)?
        }
        p.ready = true;
        atomic_write(&self.marker(), &serde_json::to_vec(&p)?)?;
        Ok(p)
    }
    fn state(&self) -> Result<Pending> {
        Ok(serde_json::from_slice(&fs::read(self.marker())?)?)
    }
    fn restore_login(&self) -> Result<()> {
        let p = self.state()?;
        let dir = self.backup_dir.join(p.stamp.to_string());
        for (has, target, name) in [
            (p.config, &self.active_config_path, "config.toml"),
            (p.auth, &self.active_auth_path, "auth.json"),
        ] {
            if has {
                atomic_replace(&dir.join(name), target)?
            } else if target.try_exists()? {
                fs::remove_file(target)?
            }
        }
        fs::remove_file(self.marker())?;
        Ok(())
    }
    fn signed_in(&self) -> Option<([u8; 32], [u8; 32])> {
        let raw = fs::read(&self.active_auth_path).ok()?;
        let v: Value = serde_json::from_slice(&raw).ok()?;
        let present = |x: &Value| x.as_str().is_some_and(|s| !s.trim().is_empty());
        if !(present(&v["OPENAI_API_KEY"])
            || present(&v["tokens"]["access_token"])
                && present(&v["tokens"]["id_token"])
                && present(&v["tokens"]["account_id"]))
        {
            return None;
        }
        validate_pair(&self.active_config_path, &self.active_auth_path).ok()?;
        Some((
            Sha256::digest(raw).into(),
            file_hash(&self.active_config_path).ok()?,
        ))
    }
    fn accept_login(&mut self) -> Result<&'static str> {
        anyhow::ensure!(
            self.state()?.ready && self.signed_in().is_some(),
            "Вход ещё не завершён"
        );
        if let Some(id) = self.current_account_id() {
            let a = self.accounts.iter().find(|a| a.id == id).unwrap();
            atomic_replace(&self.active_auth_path, &a.auth_path)?;
            Ok("Сессия обновлена без дубликата")
        } else {
            self.save_current_account()?;
            Ok("Новый профиль сохранён")
        }
    }
    pub fn login_worker(
        &mut self,
        begin: bool,
        cancel: Receiver<()>,
        progress: Sender<String>,
    ) -> Result<String> {
        fs::create_dir_all(&self.backup_dir)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.backup_dir.join("login.lock"))?;
        lock.try_lock().context("Вход уже открыт в другом окне")?;
        if begin {
            anyhow::ensure!(!self.pending(), "Вход уже начат");
            if self.restart.enabled {
                crate::desktop::stop()?
            }
            if let Err(e) = self.snapshot() {
                if self.pending() {
                    self.restore_login()?
                }
                if self.restart.enabled {
                    let _ = crate::desktop::start();
                }
                return Err(e);
            }
            if self.restart.enabled && crate::desktop::start().is_err() {
                let _ = progress.send("Откройте Codex вручную и войдите".into());
            } else {
                let _ = progress.send("Ожидаю входа в Codex".into());
            }
        }
        let mut prev = None;
        loop {
            let canceled = match cancel.recv_timeout(Duration::from_secs(1)) {
                Ok(()) => true,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => false,
                Err(_) => anyhow::bail!("Ожидание прервано"),
            };
            if !self.state()?.ready || canceled {
                let _ = progress.send("Возвращаю прежний профиль…".into());
                if self.restart.enabled {
                    crate::desktop::stop()?
                }
                self.restore_login()?;
                if self.restart.enabled {
                    crate::desktop::start().context("Файлы восстановлены. Откройте Codex")?
                }
                return Ok("Прежний профиль восстановлен".into());
            }
            let now = self.signed_in();
            if now.is_some() && now == prev {
                let msg = self.accept_login()?;
                self.save()?;
                fs::remove_file(self.marker())?;
                return Ok(msg.into());
            }
            prev = now;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(d: &Path) -> AppSettings {
        let mut s = AppSettings {
            active_config_path: d.join("config.toml"),
            active_auth_path: d.join("auth.json"),
            backup_dir: d.join("backups"),
            ..Default::default()
        };
        s.restart.enabled = false;
        fs::write(&s.active_config_path, "model='old'").unwrap();
        fs::write(&s.active_auth_path, r#"{"OPENAI_API_KEY":"old"}"#).unwrap();
        s
    }
    #[test]
    fn cancel_after_restart() {
        let t = tempfile::tempdir().unwrap();
        let s = fixture(t.path());
        s.snapshot().unwrap();
        assert!(!s.active_auth_path.exists());
        assert!(s.pending());
        assert!(s.snapshot().is_err());
        fs::write(
            &s.active_auth_path,
            r#"{"tokens":{"account_id":"incomplete"}}"#,
        )
        .unwrap();
        assert!(s.signed_in().is_none());
        s.clone().restore_login().unwrap();
        assert_eq!(
            fs::read_to_string(&s.active_config_path).unwrap(),
            "model='old'"
        );
        assert_eq!(
            fs::read_to_string(&s.active_auth_path).unwrap(),
            r#"{"OPENAI_API_KEY":"old"}"#
        );
        assert!(!s.pending());
    }
    #[test]
    fn login_twice() {
        let t = tempfile::tempdir().unwrap();
        let mut s = fixture(t.path());
        s.snapshot().unwrap();
        fs::write(
            &s.active_auth_path,
            r#"{"tokens":{"account_id":"unique","id_token":"test","access_token":"first"}}"#,
        )
        .unwrap();
        s.accept_login().unwrap();
        assert_eq!(s.accounts.len(), 1);
        assert!(s.accounts[0].auth_path.starts_with(t.path()));
        fs::write(
            &s.active_auth_path,
            r#"{"tokens":{"account_id":"unique","id_token":"test","access_token":"second"}}"#,
        )
        .unwrap();
        s.accept_login().unwrap();
        assert_eq!(s.accounts.len(), 1);
        assert!(same_file(&s.active_auth_path, &s.accounts[0].auth_path).unwrap());
    }
    #[test]
    fn background_capture() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = fixture(tmp.path());
        let auth = s.active_auth_path.clone();
        let (_cancel, rx) = std::sync::mpsc::channel();
        let (tx, progress) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || s.login_worker(true, rx, tx));
        progress.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!auth.exists());
        fs::write(auth, r#"{"OPENAI_API_KEY":"fresh"}"#).unwrap();
        worker.join().unwrap().unwrap();
        let saved: AppSettings =
            toml::from_str(&fs::read_to_string(tmp.path().join("settings.toml")).unwrap()).unwrap();
        assert!(!saved.pending());
        assert_eq!(saved.accounts.len(), 1);
        assert!(saved.current_account_id().is_some());
    }
}
