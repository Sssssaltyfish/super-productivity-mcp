use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as V, json};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;
type Clock = BTreeMap<String, u64>;
#[derive(Debug, Deserialize, Serialize, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Pointer {
    pub sync_version: u64,
    pub vector_clock: Clock,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(flatten)]
    extra: Map<String, V>,
}
impl Pointer {
    pub fn pin(&mut self, file: String) {
        self.file = Some(file);
        self.extra.remove("rev");
    }
    pub fn name(&self) -> Result<&str> {
        let Some(f) = self.file.as_deref() else {
            return Ok("sync-state.json");
        };
        let suffix = f
            .strip_prefix(&format!("sync-state__{}__", self.sync_version))
            .and_then(|s| s.strip_suffix(".json"))
            .context("unexpected snapshot path")?;
        ensure!(
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "unsafe snapshot path"
        );
        Ok(f)
    }
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Log {
    version: u8,
    schema_version: u64,
    pub sync_version: u64,
    vector_clock: Clock,
    pub snapshot_ref: Pointer,
    client_id: String,
    last_modified: i64,
    recent_ops: Vec<V>,
    #[serde(flatten)]
    extra: Map<String, V>,
}
impl Log {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 3 && self.schema_version == 4 && !self.extra.contains_key("migration"),
            "unsupported sync format or migration"
        );
        let base = self.snapshot_ref.sync_version;
        ensure!(
            base <= self.sync_version
                && self
                    .snapshot_ref
                    .vector_clock
                    .iter()
                    .all(|(k, v)| self.vector_clock.get(k) >= Some(v)),
            "invalid snapshot clock"
        );
        let mut last = base;
        let mut ids = HashSet::new();
        for op in &self.recent_ops {
            let sv = op["sv"].as_u64().context("missing batch version")?;
            if sv <= base {
                continue;
            }
            ensure!(
                sv >= last
                    && sv - last <= 1
                    && ids.insert(op["id"].as_str().context("missing op id")?),
                "discontinuous or duplicated operations"
            );
            ensure!(
                op["s"].as_u64().is_some_and(|v| v <= 4),
                "unsupported operation schema"
            );
            let vector = op["v"].as_object().context("operation clock missing")?;
            ensure!(
                vector.iter().all(|(k, n)| n
                    .as_u64()
                    .is_some_and(|n| self.vector_clock.get(k) >= Some(&n))),
                "operation clock exceeds log clock"
            );
            last = sv;
        }
        ensure!(last == self.sync_version, "snapshot gap");
        if self.extra.get("oldestBatchComplete") != Some(&V::Bool(true)) && last > base {
            ensure!(
                self.extra
                    .get("oldestOpSyncVersion")
                    .and_then(V::as_u64)
                    .is_some_and(|v| v <= base),
                "partial batch"
            );
        }
        Ok(())
    }
    pub fn replay(&self, snap: &Snapshot) -> Result<View> {
        ensure!(
            snap.version == 3
                && snap.schema_version <= 4
                && snap.sync_version == self.snapshot_ref.sync_version
                && snap.vector_clock == self.snapshot_ref.vector_clock,
            "snapshot does not match committed pointer"
        );
        let mut view = snap.state.clone();
        for op in &self.recent_ops {
            if op["sv"].as_u64().context("batch")? > snap.sync_version {
                view.apply(op)?
            }
        }
        Ok(view)
    }
    pub fn append(&mut self, client: &str, event: Event, now: i64) -> Result<String> {
        ensure!(
            self.recent_ops.len() < 2000,
            "operation log full, sync with SP first"
        );
        ensure!(
            self.sync_version < (1 << 53) - 1
                && self.vector_clock.values().all(|n| *n < (1 << 53) - 1),
            "clock exceeds SP safe integer range"
        );
        let next = self.vector_clock.entry(client.to_owned()).or_default();
        *next = next.checked_add(1).context("clock overflow")?;
        self.sync_version = self
            .sync_version
            .checked_add(1)
            .context("version overflow")?;
        self.client_id = client.into();
        self.last_modified = now;
        let id = Uuid::now_v7().to_string();
        let Event {
            code,
            kind,
            entity,
            target,
            payload,
        } = event;
        if self.recent_ops.is_empty() {
            self.extra
                .insert("oldestOpSyncVersion".into(), json!(self.sync_version));
            self.extra.insert("oldestBatchComplete".into(), json!(true));
        }
        self.recent_ops.push(json!({
            "id": id, "a": code, "o": kind, "e": entity,
            "d": target, "ds": [target],
            "p": { "actionPayload": payload, "entityChanges": [] },
            "c": client, "v": self.vector_clock, "t": now,
            "s": self.schema_version, "sv": self.sync_version
        }));
        Ok(id)
    }
    pub fn contains(&self, id: &str) -> bool {
        self.recent_ops.iter().any(|op| op["id"] == id)
    }
}
pub struct Event {
    pub code: &'static str,
    pub kind: &'static str,
    pub entity: &'static str,
    pub target: String,
    pub payload: V,
}
#[derive(Default, Deserialize, Clone)]
pub struct Entities {
    pub entities: BTreeMap<String, V>,
}
#[derive(Default, Deserialize)]
struct Archive {
    task: ArchivedTasks,
}
// Keep the large, cold part of a snapshot as compact JSON, including fields
// we don't index. Only detail queries need a complete archived task.
#[derive(Default, Deserialize)]
struct ArchivedTasks {
    entities: BTreeMap<String, Box<serde_json::value::RawValue>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    version: u8,
    schema_version: u64,
    sync_version: u64,
    vector_clock: Clock,
    state: View,
    #[serde(default)]
    archive_old: Option<Archive>,
    #[serde(default)]
    archive_young: Option<Archive>,
}
impl Snapshot {
    pub fn history(&self) -> impl Iterator<Item = (&String, &str)> {
        [&self.archive_young, &self.archive_old]
            .into_iter()
            .flatten()
            .flat_map(|a| a.task.entities.iter().map(|(id, raw)| (id, raw.get())))
    }
    pub fn archived(&self, id: &str) -> Result<Option<V>> {
        [&self.archive_young, &self.archive_old]
            .into_iter()
            .flatten()
            .find_map(|a| a.task.entities.get(id))
            .map(|v| serde_json::from_str(v.get()))
            .transpose()
            .map_err(Into::into)
    }
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    task: Entities,
    project: Entities,
    tag: Entities,
    #[serde(default)]
    task_repeat_cfg: Entities,
    #[serde(skip)]
    pub archived: BTreeMap<String, V>,
    #[serde(skip)]
    pub removed: HashSet<String>,
}
fn change(m: &mut Entities, c: &V) -> Result<()> {
    let id = c["id"].as_str().context("change lacks id")?;
    let v = m.entities.get_mut(id).context("unknown update target")?;
    let patch = c["changes"].as_object().context("missing changes")?;
    ensure!(!patch.contains_key("id"), "id change unsupported");
    v.as_object_mut()
        .context("invalid entity")?
        .extend(patch.clone());
    Ok(())
}
fn add(m: &mut Entities, v: &V) -> Result<()> {
    let id = v["id"].as_str().context("entity lacks id")?;
    ensure!(
        m.entities.insert(id.into(), v.clone()).is_none(),
        "duplicate create"
    );
    Ok(())
}
impl View {
    pub fn tasks(&self) -> &BTreeMap<String, V> {
        &self.task.entities
    }
    pub fn projects(&self) -> &BTreeMap<String, V> {
        &self.project.entities
    }
    pub fn tags(&self) -> &BTreeMap<String, V> {
        &self.tag.entities
    }
    pub fn repeats(&self) -> &BTreeMap<String, V> {
        &self.task_repeat_cfg.entities
    }
    fn remove(&mut self, id: &str, archive: bool) {
        if let Some(v) = self.task.entities.remove(id) {
            if let Some(ids) = v["parentId"]
                .as_str()
                .and_then(|k| self.task.entities.get_mut(k))
                .and_then(|parent| parent["subTaskIds"].as_array_mut())
            {
                ids.retain(|s| s != id)
            }
            if let Some(children) = v["subTaskIds"].as_array() {
                for c in children.iter().filter_map(V::as_str) {
                    self.remove(c, archive)
                }
            }
            if archive {
                self.archived.insert(id.into(), v);
            }
        }
    }
    fn resolve(&mut self, id: &V) -> Result<&mut V> {
        self.task
            .entities
            .get_mut(id.as_str().context("missing task id")?)
            .context("unknown task")
    }
    fn update_task(&mut self, patch: &V) -> Result<()> {
        change(&mut self.task, patch)?;
        let changes = &patch["changes"];
        let task = self.resolve(&patch["id"])?;
        if changes["isDone"] == true
            && let Some(tags) = task["tagIds"].as_array_mut()
        {
            tags.retain(|id| id != "KANBAN_IN_PROGRESS");
        }
        if changes["dueWithTime"].is_number() {
            task["dueDay"] = V::Null
        }
        if let Some(project) = changes["projectId"].as_str() {
            ensure!(task["parentId"].is_null(), "step cannot move independently");
            let children = task["subTaskIds"].clone();
            ensure!(
                project.is_empty() || self.projects().contains_key(project),
                "invalid project"
            );
            for child in children.as_array().into_iter().flatten() {
                self.resolve(child)?["projectId"] = json!(project)
            }
        }
        Ok(())
    }
    fn apply(&mut self, op: &V) -> Result<()> {
        let a = op["a"].as_str().context("no action")?;
        let p = &op["p"]["actionPayload"];
        match a {
            "HA" | "TA" => {
                let mut t = p["task"].clone();
                if a == "TA" {
                    let parent = p["parentId"].as_str().context("missing parent")?;
                    let pt = self
                        .task
                        .entities
                        .get_mut(parent)
                        .context("missing parent task")?;
                    pt["subTaskIds"]
                        .as_array_mut()
                        .context("bad children")?
                        .push(t["id"].clone());
                    t["parentId"] = json!(parent);
                    t["projectId"] = pt["projectId"].clone();
                }
                add(&mut self.task, &t)?
            }
            "HU" => self.update_task(&p["task"])?,
            "HD" => self.remove(op["d"].as_str().context("no task id")?, false),
            "HDM" | "HX" => {
                for v in p["tasks"]
                    .as_array()
                    .or_else(|| p["taskIds"].as_array())
                    .or_else(|| op["ds"].as_array())
                    .context("no task ids")?
                {
                    self.remove(
                        v.as_str()
                            .or_else(|| v["id"].as_str())
                            .context("invalid target")?,
                        a == "HX",
                    )
                }
            }
            "PA" => add(&mut self.project, &p["project"])?,
            "PU" => change(&mut self.project, &p["project"])?,
            "GA" => add(&mut self.tag, &p["tag"])?,
            "GU" => change(&mut self.tag, &p["tag"])?,
            "RU" => change(&mut self.task_repeat_cfg, &p["taskRepeatCfg"])?,
            "RA" => {
                add(&mut self.task_repeat_cfg, &p["taskRepeatCfg"])?;
                self.resolve(&p["taskId"])?["repeatCfgId"] = p["taskRepeatCfg"]["id"].clone();
            }
            "RUM" => {
                for id in p["ids"].as_array().context("repeat ids")? {
                    change(
                        &mut self.task_repeat_cfg,
                        &json!({"id":id,"changes":p["changes"]}),
                    )?
                }
            }
            "HUM" => {
                for c in p["tasks"].as_array().context("updates")? {
                    self.update_task(c)?
                }
            }
            "HMP" => {
                let t = self.resolve(&p["task"]["id"])?;
                t["projectId"] = p["targetProjectId"].clone();
                for child in t["subTaskIds"].clone().as_array().into_iter().flatten() {
                    self.resolve(child)?["projectId"] = p["targetProjectId"].clone();
                }
            }
            "HR" => {
                for t in std::iter::once(&p["task"])
                    .chain(p["subTasks"].as_array().into_iter().flatten())
                {
                    let id = t["id"].as_str().context("restore id")?;
                    self.archived.remove(id);
                    self.removed.insert(id.into());
                    let mut restored = t.clone();
                    if t["id"] == p["task"]["id"] {
                        restored["isDone"] = json!(false);
                        restored
                            .as_object_mut()
                            .context("invalid task")?
                            .remove("doneOn");
                    }
                    add(&mut self.task, &restored)?;
                }
            }
            "HS" | "HSR" | "HSX" | "HRX" | "HDL" | "HXD" | "HCR" | "LP" => {
                let t = self.resolve(&op["d"])?;
                match a {
                    "HS" | "HSR" => {
                        t["dueDay"] = V::Null;
                        t["dueWithTime"] = p["dueWithTime"].clone();
                        t["remindAt"] = p["remindAt"].clone()
                    }
                    "HSX" | "LP" => {
                        t["dueWithTime"] = V::Null;
                        t["remindAt"] = V::Null;
                        t["dueDay"] = if a == "LP" {
                            p["day"].clone()
                        } else if p["isLeaveInToday"] == true {
                            p["today"].clone()
                        } else {
                            V::Null
                        }
                    }
                    "HRX" => t["remindAt"] = V::Null,
                    "HCR" => t["deadlineRemindAt"] = V::Null,
                    _ => {
                        for k in ["deadlineDay", "deadlineWithTime", "deadlineRemindAt"] {
                            t[k] = p[k].clone()
                        }
                    }
                }
            }
            "HPT" | "HRT" | "HDT" => {
                for id in p["taskIds"].as_array().context("plan ids")? {
                    let t = self.resolve(id)?;
                    if a == "HRT" || p["isClearScheduledTime"] == true {
                        t["dueWithTime"] = V::Null;
                        t["remindAt"] = V::Null
                    }
                    t["dueDay"] = if a == "HRT" {
                        V::Null
                    } else {
                        json!(p["today"].as_str().context("missing today")?)
                    };
                }
            }
            "MP" | "MG" | "MU" | "MD" | "CU" | "TUU" | "GO" | "PO" | "HMT" | "TMU" | "TMD"
            | "TMT" | "TMB" | "NA" | "NU" | "ND" => {}
            _ => bail!(
                "unsupported action {a} at batch {}, sync view withheld",
                op["sv"]
            ),
        }
        Ok(())
    }
}
