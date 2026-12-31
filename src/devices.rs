use super::Controller;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Device {
    pub id: String,
    pub client_id: String,
    pub key: String,
    pub last_login: u64,
    pub trusted: bool,
    #[serde(default)]
    pub delegated: bool,
    services: Vec<String>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub(super) struct Directory {
    #[serde(skip)]
    path: Option<PathBuf>,
    binding: String,
    pub rows: BTreeMap<String, Device>,
}

impl Directory {
    pub fn open(path: &Path, c: &crate::identity::Config) -> Result<Self> {
        let path = path.with_extension("devices.json");
        let binding = serde_json::to_string(&(&c.uuid, &c.id, &c.key, &c.server, c.pk()?.0))?;
        let mut dir: Self = match std::fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        if dir.binding != binding {
            dir.rows.clear();
        }
        dir.binding = binding;
        dir.path = Some(path);
        Ok(dir)
    }
    pub fn trusts(&self, who: &Controller) -> bool {
        !who.client_id.is_empty()
            && self.rows.get(&who.key).is_some_and(|d| {
                d.trusted && d.client_id == who.client_id && d.services == who.services
            })
    }
    pub fn delegated(&self, who: &Controller) -> bool {
        !who.client_id.is_empty()
            && self.rows.get(&who.key).is_some_and(|d| {
                d.delegated && d.client_id == who.client_id && d.services == who.services
            })
    }
    pub fn set_delegate(&mut self, id: &str, enable: bool) -> Result<String> {
        let mut next = self.clone();
        let row = next
            .rows
            .values_mut()
            .find(|d| d.id == id)
            .ok_or_else(|| anyhow::anyhow!("device not found"))?;
        row.delegated = enable;
        let key = row.key.clone();
        self.commit(next)?;
        Ok(key)
    }
    fn commit(&mut self, next: Self) -> Result<()> {
        if let Some(p) = &self.path {
            crate::identity::atomic_json(p, &next)?;
        }
        *self = next;
        Ok(())
    }
    pub fn record(&mut self, who: &Controller, remember: bool) -> Result<()> {
        ensure!(!who.client_id.is_empty(), "unsigned device");
        let mut next = self.clone();
        let old = self
            .rows
            .get(&who.key)
            .filter(|d| d.client_id == who.client_id);
        let row = Device {
            id: old
                .map(|d| d.id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            client_id: who.client_id.clone(),
            key: who.key.clone(),
            delegated: self.delegated(who),
            trusted: remember || self.trusts(who),
            services: who.services.clone(),
            last_login: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
        };
        if !next.rows.contains_key(&who.key) && next.rows.len() >= 128 {
            let remove = next
                .rows
                .values()
                .filter(|d| !d.trusted && !d.delegated)
                .min_by_key(|d| d.last_login)
                .map(|d| d.key.clone())
                .ok_or_else(|| anyhow::anyhow!("directory full"))?;
            next.rows.remove(&remove);
        }
        next.rows.insert(who.key.clone(), row);
        self.commit(next)
    }
    pub fn forget(&mut self, id: &str) -> Result<String> {
        let mut next = self.clone();
        let key = next
            .rows
            .values()
            .find(|d| d.id == id)
            .map(|d| d.key.clone())
            .ok_or_else(|| anyhow::anyhow!("device not found"))?;
        next.rows.remove(&key);
        self.commit(next)?;
        Ok(key)
    }
}
