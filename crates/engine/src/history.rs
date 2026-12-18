use crate::AnonymousResult;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

type Key = (String, String, String);
pub(super) const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_VERSIONS: usize = 64;
pub(super) const MAX_ROWS: usize = 1024;
pub(super) const MAX_FIELDS: usize = 128;

#[derive(Clone)]
pub(crate) enum Scope {
    Track(Key),
    Table(Key),
    Dataset(String, String),
    All,
}
struct Version {
    start: i64,
    end: i64,
    data: Arc<AnonymousResult>,
    bytes: usize,
}
#[derive(Default)]
pub(crate) struct History {
    tables: HashMap<Key, Vec<Version>>,
    active_all: usize,
    active_datasets: HashMap<(String, String), usize>,
    active_tables: HashMap<Key, usize>,
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(i64::MAX as u128) as i64
}
impl History {
    pub fn clear(&mut self) {
        self.tables.clear();
    }
    fn invalidate_scope(&mut self, scope: &Scope) {
        match scope {
            Scope::Track(_) => {}
            Scope::All => self.clear(),
            Scope::Table((p, d, t)) => self.invalidate(p, d, t),
            Scope::Dataset(p, d) => self
                .tables
                .retain(|(project, dataset, _), _| project != p || dataset != d),
        }
    }
    pub fn begin(&mut self, scope: &Scope) {
        self.invalidate_scope(scope);
        match scope {
            Scope::Track(key) | Scope::Table(key) => {
                *self.active_tables.entry(key.clone()).or_default() += 1
            }
            Scope::Dataset(p, d) => {
                *self
                    .active_datasets
                    .entry((p.clone(), d.clone()))
                    .or_default() += 1
            }
            Scope::All => self.active_all += 1,
        }
    }
    pub fn end(&mut self, scope: &Scope) {
        self.invalidate_scope(scope);
        match scope {
            Scope::Track(key) | Scope::Table(key) => {
                if let Some(count) = self.active_tables.get_mut(key) {
                    *count -= 1;
                    if *count == 0 {
                        self.active_tables.remove(key);
                    }
                }
            }
            Scope::Dataset(p, d) => {
                let key = (p.clone(), d.clone());
                if let Some(count) = self.active_datasets.get_mut(&key) {
                    *count -= 1;
                    if *count == 0 {
                        self.active_datasets.remove(&key);
                    }
                }
            }
            Scope::All => self.active_all = self.active_all.saturating_sub(1),
        }
    }
    fn blocked(&self, key: &Key) -> bool {
        self.active_all != 0
            || self
                .active_datasets
                .contains_key(&(key.0.clone(), key.1.clone()))
    }
    pub fn invalidate(&mut self, p: &str, d: &str, t: &str) {
        self.tables.remove(&(p.into(), d.into(), t.into()));
    }
    pub fn record(&mut self, key: Key, start: i64, end: i64, data: Arc<AnonymousResult>) {
        if self.blocked(&key) || self.active_tables.get(&key) != Some(&1) {
            self.tables.remove(&key);
            return;
        }
        let bytes = data
            .batches
            .iter()
            .map(|batch| batch.get_array_memory_size())
            .sum::<usize>();
        if data.total_rows > MAX_ROWS || bytes > MAX_BYTES {
            self.tables.remove(&key);
            return;
        }
        let versions = self.tables.entry(key.clone()).or_default();
        versions.push(Version {
            start,
            end,
            data,
            bytes,
        });
        while self
            .tables
            .values()
            .flatten()
            .map(|v| v.bytes)
            .sum::<usize>()
            > MAX_BYTES
            || self.tables.values().map(Vec::len).sum::<usize>() > MAX_VERSIONS
        {
            let Some(oldest) = self
                .tables
                .iter()
                .filter_map(|(key, versions)| versions.first().map(|v| (key.clone(), v.start)))
                .min_by_key(|(_, start)| *start)
                .map(|(key, _)| key)
            else {
                break;
            };
            let versions = self.tables.get_mut(&oldest).unwrap();
            versions.remove(0);
            if versions.is_empty() {
                self.tables.remove(&oldest);
            }
        }
    }
    pub fn get(&self, p: &str, d: &str, t: &str, at: i64) -> Option<Arc<AnonymousResult>> {
        let key = (p.into(), d.into(), t.into());
        if at > now() || self.blocked(&key) || self.active_tables.contains_key(&key) {
            return None;
        }
        let versions = self.tables.get(&key)?;
        if versions.iter().any(|v| at >= v.start && at < v.end) {
            return None;
        }
        versions
            .iter()
            .rev()
            .find(|v| v.end <= at)
            .map(|v| v.data.clone())
    }
}

pub(crate) struct MutationGuard {
    pub history: Arc<std::sync::Mutex<History>>,
    pub scope: Scope,
}
impl Drop for MutationGuard {
    fn drop(&mut self) {
        if let Ok(mut history) = self.history.lock() {
            history.end(&self.scope);
        }
    }
}
