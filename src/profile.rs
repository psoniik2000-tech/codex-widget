use crate::core::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Default)]
pub struct Info {
    pub name: String,
    pub plan: String,
    pub until: Option<String>,
    pub api: bool,
}
fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}
fn claims(a: &Value) -> Option<Value> {
    let body = a["tokens"]["id_token"].as_str()?.split('.').nth(1)?;
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body.trim_end_matches('=')).ok()?).ok()
}
fn field(v: &Value, k: &str) -> Option<String> {
    v[k].as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
pub fn identity(path: &Path) -> Option<String> {
    let a = read(path)?;
    if let Some(id) = field(&a["tokens"], "account_id") {
        let j = claims(&a).unwrap_or_default();
        return Some(format!(
            "acct/{id}/{}",
            field(&j, "sub").unwrap_or_default()
        ));
    }
    if let Some(key) = field(&a, "OPENAI_API_KEY") {
        use sha2::{Digest, Sha256};
        return Some(format!("api/{:x}", Sha256::digest(key)));
    }
    None
}
pub fn info(config: &Path, auth: &Path) -> Info {
    let a = read(auth).unwrap_or_default();
    let j = claims(&a).unwrap_or_default();
    let meta = &j["https://api.openai.com/auth"];
    let c = fs::read_to_string(config)
        .ok()
        .and_then(|s| s.parse::<toml::Table>().ok())
        .unwrap_or_default();
    let get = |k: &str| c.get(k)?.as_str().map(str::to_string);
    let provider = get("model_provider").and_then(|p| {
        c.get("model_providers")?
            .get(p)?
            .get("name")?
            .as_str()
            .map(str::to_string)
    });
    let api = field(&a, "OPENAI_API_KEY").is_some() && j.is_null();
    let name = get("account_name")
        .or_else(|| get("name"))
        .or_else(|| field(&j, "name"))
        .or_else(|| field(&j, "email"))
        .or(provider)
        .or_else(|| get("profile"))
        .unwrap_or_default();
    Info {
        name,
        api,
        plan: if api {
            "API".into()
        } else {
            field(meta, "chatgpt_plan_type")
                .unwrap_or_else(|| "Codex".into())
                .to_uppercase()
        },
        until: field(meta, "chatgpt_subscription_active_until"),
    }
}
fn quota(r: &Value, minutes: i64) -> Option<QuotaSnapshot> {
    let w = [&r["primary"], &r["secondary"]]
        .into_iter()
        .find(|w| w["window_minutes"].as_i64() == Some(minutes))?;
    Some(QuotaSnapshot {
        used: Some(w["used_percent"].as_f64()?),
        limit: Some(100.),
        reset_at: w["resets_at"]
            .as_i64()
            .and_then(|n| DateTime::from_timestamp(n, 0))
            .map(|t| t.to_rfc3339()),
    })
}
fn parse(line: &[u8]) -> Option<(i64, SubscriptionSnapshot)> {
    let v: Value = serde_json::from_slice(line).ok()?;
    if v["type"] != "event_msg" || v["payload"]["type"] != "token_count" {
        return None;
    }
    let r = &v["payload"]["rate_limits"];
    if !matches!(r["limit_id"].as_str(), None | Some("codex")) {
        return None;
    }
    let t = v["timestamp"].as_str()?.parse::<DateTime<Utc>>().ok()?;
    let s = SubscriptionSnapshot {
        five_hour: quota(r, 300),
        weekly: quota(r, 10080),
        fetched_at: Some(t.to_rfc3339()),
        source: Some("Codex".into()),
        expires_at: None,
    };
    (!s.is_empty()).then_some((t.timestamp_millis(), s))
}
pub fn refresh(s: &mut AppSettings) -> bool {
    let mut changed = false;
    let active = identity(&s.active_auth_path);
    let ids: Vec<_> = s.accounts.iter().map(|a| identity(&a.auth_path)).collect();
    let mut events = vec![];
    let mut backups: Vec<_> = fs::read_dir(&s.backup_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.parse::<i64>().ok()?, e.path())))
        .collect();
    backups.sort_by_key(|x| x.0);
    for (t, p) in backups.into_iter().rev().take(32) {
        events.push((t, identity(&p.join("auth.json"))));
    }
    let Some(home) = s.active_auth_path.parent() else {
        return false;
    };
    let mut files = vec![];
    for day in 0..3 {
        let dir = home.join("sessions").join(
            (chrono::Local::now() - chrono::Duration::days(day))
                .format("%Y/%m/%d")
                .to_string(),
        );
        for f in fs::read_dir(dir).into_iter().flatten().flatten() {
            if f.path().extension().is_some_and(|e| e == "jsonl") {
                files.push((f.metadata().and_then(|m| m.modified()).ok(), f.path()))
            }
        }
    }
    files.sort_by_key(|x| x.0);
    let mut latest = vec![0; s.accounts.len()];
    for (i, a) in s.accounts.iter_mut().enumerate() {
        let m = info(&a.config_path, &a.auth_path);
        if !m.name.is_empty()
            && matches!(
                a.name.as_str(),
                "Основной аккаунт" | "CLI аккаунт" | "Текущий аккаунт" | "Аккаунт"
            )
            && a.name != m.name
        {
            a.name = m.name;
            changed = true
        }
        if let Some(old) = &a.subscription {
            latest[i] = old
                .fetched_at
                .as_deref()
                .and_then(|x| x.parse::<DateTime<Utc>>().ok())
                .map_or(0, |v| v.timestamp_millis())
        }
    }
    for (_, p) in files.into_iter().rev().take(12) {
        let Ok(mut f) = fs::File::open(p) else {
            continue;
        };
        let mut buf = vec![];
        let pos = f
            .metadata()
            .map_or(0, |m| m.len().saturating_sub(2_000_000));
        if f.seek(SeekFrom::Start(pos)).is_err() || f.take(2_000_000).read_to_end(&mut buf).is_err()
        {
            continue;
        }
        for line in buf
            .rsplit(|&b| b == 10)
            .filter(|l| l.len() < 32768 && l.windows(13).any(|w| w == b"\"rate_limits\""))
        {
            let Some((t, mut snap)) = parse(line) else {
                continue;
            };
            // Backup records capture the outgoing profile. Only backfill a bounded interval
            // with matching identities at both ends. Never guess from plan or file name.
            let owner = if events.first().is_none_or(|e| t > e.0) {
                &active
            } else {
                let Some(pair) = events
                    .windows(2)
                    .find(|p| p[1].0 < t && t <= p[0].0 && p[0].1 == p[1].1)
                else {
                    continue;
                };
                &pair[0].1
            };
            let Some(i) = ids.iter().position(|id| id.is_some() && id == owner) else {
                continue;
            };
            if t <= latest[i] || !owner.as_ref().is_some_and(|x| x.starts_with("acct/")) {
                continue;
            }
            latest[i] = t;
            snap.expires_at = s.accounts[i]
                .subscription
                .as_ref()
                .and_then(|x| x.expires_at.clone());
            s.accounts[i].subscription = Some(snap);
            changed = true;
        }
    }
    changed
}
#[test]
fn real_windows() {
    let (_,s)=parse(br#"{"timestamp":"2026-12-23T08:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":3,"window_minutes":300},"secondary":{"used_percent":79,"window_minutes":10080}}}}"#).unwrap();
    assert_eq!(s.five_hour.unwrap().used, Some(3.));
    assert_eq!(s.weekly.unwrap().used, Some(79.));
}
