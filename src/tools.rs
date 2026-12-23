use crate::model::{Event, Snapshot, View};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rmcp::{
    model::Tool,
    schemars::{self, JsonSchema},
};
use serde::Deserialize;
use serde_json::{Value as V, json};
use uuid::Uuid;

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct Query {
    query: Option<String>,
    project_id: Option<String>,
    tag_id: Option<String>,
    done: Option<bool>,
    include_archived: Option<bool>,
    offset: Option<usize>,
    limit: Option<usize>,
    /// Inclusive local date, YYYY-MM-DD. Filters completion dates in history and scheduled days elsewhere.
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Id {
    id: String,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
    title: String,
    notes: Option<String>,
    project_id: Option<String>,
    due_day: Option<NaiveDate>,
    tag_ids: Option<Vec<String>>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    id: String,
    title: Option<String>,
    notes: Option<String>,
    tag_ids: Option<Vec<String>>,
    due_day: Option<NaiveDate>,
    clear_day: Option<bool>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Sub {
    parent_id: String,
    title: String,
    notes: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Named {
    title: String,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize, JsonSchema)]
struct Write<T> {
    /// Copy the revision from the latest read. A stale revision cannot change data.
    revision: String,
    #[serde(flatten)]
    data: T,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveTo {
    id: String,
    project_id: String,
}
#[derive(Deserialize, JsonSchema, serde::Serialize)]
#[serde(rename_all = "UPPERCASE")]
enum Cycle {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    id: String,
    cycle: Cycle,
    every: Option<u16>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PauseRule {
    id: String,
    paused: bool,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Confirm {
    id: String,
    confirm: bool,
}
pub enum Mutation {
    Move(MoveTo),
    Repeat(Schedule),
    Pause(PauseRule),
    Remove(Confirm, bool),
    Create(Create),
    Edit(Edit),
    Done(Id, bool),
    Sub(Sub),
    Project(Named),
    Tag(Named),
}
pub enum Read {
    Status,
    Tasks(Query),
    Today(Query),
    History(Query),
    One(Id),
    Projects,
    Tags,
    Repeats,
}
pub enum Request {
    Read(Read),
    Write(String, Mutation),
}
fn spec<T: JsonSchema>(name: &'static str, description: &'static str) -> Tool {
    let mut s = schemars::schema_for!(T);
    s.remove("$schema");
    Tool::new(
        name,
        description,
        std::sync::Arc::new(s.to_value().as_object().unwrap().clone()),
    )
}
pub fn catalog(write: bool) -> Vec<Tool> {
    let mut tools = vec![
        spec::<Empty>(
            "sp_status",
            "Sync version, counts and revision. Read before writing.",
        ),
        spec::<Query>(
            "sp_list_tasks",
            "List active tasks, optionally search title and notes or include archives. Default limit 30, maximum 100.",
        ),
        spec::<Query>(
            "sp_today",
            "Open tasks scheduled or overdue through today in Shanghai, including deadlines.",
        ),
        spec::<Query>(
            "sp_history",
            "Completed tasks including archive, newest first. Dates use Shanghai time.",
        ),
        spec::<Id>(
            "sp_get_task",
            "Get one task by id including its notes and steps.",
        ),
        spec::<Empty>("sp_list_projects", "List project IDs and names."),
        spec::<Empty>("sp_list_tags", "List tag IDs and names."),
        spec::<Empty>("sp_list_recurring", "List repeat schedules."),
    ];
    if write {
        tools.extend([
            spec::<Write<Create>>("sp_create_task", "Create one task. Defaults to Inbox."),
            spec::<Write<Edit>>(
                "sp_update_task",
                "Edit title, notes, tags or schedule. clear_day removes an untimed schedule.",
            ),
            spec::<Write<Id>>(
                "sp_complete_task",
                "Complete a task with no children, including one step under an open parent. No cascading completion.",
            ),
            spec::<Write<Id>>(
                "sp_reopen_task",
                "Reopen a completed task or step in active storage. No cascading changes.",
            ),
            spec::<Write<Sub>>("sp_add_subtask", "Add a step under an open top-level task."),
            spec::<Write<Named>>("sp_create_project", "Create a uniquely named project."),
            spec::<Write<Named>>("sp_create_tag", "Create a uniquely named tag."),
            spec::<Write<MoveTo>>("sp_move_task","Move an independent root task with its steps to a project."),
            spec::<Write<Schedule>>("sp_create_recurring","Add a repeat rule to a scheduled task. First day is its existing due day."),
            spec::<Write<PauseRule>>("sp_pause_recurring","Pause or resume by rule id."),
            spec::<Write<Confirm>>("sp_archive_task","Archive one completed standalone task. Requires confirm=true."),
            spec::<Write<Confirm>>("sp_delete_task","Delete one standalone task. Requires confirm=true."),
        ]);
    }
    tools
}
impl Request {
    pub fn parse(name: &str, args: V, allow: bool) -> Result<Self> {
        use Mutation::*;
        use Read::*;
        macro_rules! write {
            ($cmd:expr) => {{
                ensure!(allow, "writes disabled");
                let w: Write<_> = serde_json::from_value(args)?;
                return Ok(Self::Write(w.revision, ($cmd)(w.data)));
            }};
        }
        Ok(Self::Read(match name {
            "sp_status" => Status,
            "sp_list_tasks" => Tasks(serde_json::from_value(args)?),
            "sp_today" => Today(serde_json::from_value(args)?),
            "sp_history" => History(serde_json::from_value(args)?),
            "sp_get_task" => One(serde_json::from_value(args)?),
            "sp_list_projects" => Projects,
            "sp_list_tags" => Tags,
            "sp_list_recurring" => Repeats,
            "sp_create_task" => write!(Create),
            "sp_add_subtask" => write!(Sub),
            "sp_update_task" => write!(Edit),
            "sp_complete_task" => write!(|v| Done(v, true)),
            "sp_reopen_task" => write!(|v| Done(v, false)),
            "sp_create_project" => write!(Project),
            "sp_create_tag" => write!(Tag),
            "sp_move_task" => write!(Move),
            "sp_create_recurring" => write!(Repeat),
            "sp_pause_recurring" => write!(Pause),
            "sp_archive_task" => write!(|v| Remove(v, true)),
            "sp_delete_task" => write!(|v| Remove(v, false)),
            _ => bail!("unknown tool"),
        }))
    }
}
fn local(ms: i64) -> Option<NaiveDate> {
    Some(
        DateTime::from_timestamp_millis(ms)?
            .with_timezone(&FixedOffset::east_opt(28800)?)
            .date_naive(),
    )
}
fn date(t: &V, key: &str, timed: &str) -> Option<NaiveDate> {
    t[timed]
        .as_i64()
        .and_then(local)
        .or_else(|| t[key].as_str()?.parse().ok())
}
fn names<'a>(items: impl Iterator<Item = &'a V>) -> V {
    V::Array(
        items
            .map(|v| json!({"id":v["id"],"title":v["title"],"archived":v["isArchived"]}))
            .collect(),
    )
}
impl View {
    pub fn query(&self, what: &Read, snap: &Snapshot) -> Result<V> {
        use Read::*;
        let archive = || {
            snap.history().filter(|(id, _)| {
                !self.removed.contains(*id)
                    && !self.tasks().contains_key(*id)
                    && !self.archived.contains_key(*id)
            })
        };
        let lookup = |id: &str| -> Result<V> {
            if let Some(t) = self.tasks().get(id).or_else(|| self.archived.get(id)) {
                return Ok(t.clone());
            }
            ensure!(!self.removed.contains(id), "task not found");
            snap.archived(id)?.context("task not found")
        };
        let q = match what {
            Status => {
                return Ok(
                    json!({"active":self.tasks().len(),"archive":archive().count()+self.archived.len(),"projects":self.projects().len(),"recurring":self.repeats().len()}),
                );
            }
            Projects => return Ok(names(self.projects().values())),
            Tags => return Ok(names(self.tags().values())),
            Repeats => return Ok(json!(self.repeats().values().collect::<Vec<_>>())),
            One(Id { id }) => {
                let t = lookup(id)?;
                let steps = t["subTaskIds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|k| lookup(k.as_str().context("invalid child")?))
                    .collect::<Result<Vec<_>>>()?;
                return Ok(json!({"task":t,"steps":steps}));
            }
            Tasks(q) | History(q) | Today(q) => q,
        };
        let history = matches!(what, History(_));
        let today = matches!(what, Today(_));
        let needle = q.query.as_deref().unwrap_or("").to_lowercase();
        let now = local(Utc::now().timestamp_millis()).unwrap();
        let mut rows = Vec::new();
        let arch = history || (!today && q.include_archived.unwrap_or(false));
        // Only retain a sort key and a borrowed id per match.
        for row in self
            .tasks()
            .iter()
            .map(|(k, t)| (k, std::borrow::Cow::Borrowed(t), false))
            .chain(
                arch.then_some(&self.archived)
                    .into_iter()
                    .flatten()
                    .map(|(k, t)| (k, std::borrow::Cow::Borrowed(t), true)),
            )
            .map(Ok)
            .chain(arch.then(archive).into_iter().flatten().map(|(k, s)| {
                serde_json::from_str(s).map(|v| (k, std::borrow::Cow::Owned(v), true))
            }))
        {
            let (id, item, old) = row?;
            let t = item.as_ref();
            let done = t["isDone"] == true;
            if history && !done || today && done || q.done.is_some_and(|d| d != done) {
                continue;
            }
            if q.project_id.as_ref().is_some_and(|p| t["projectId"] != *p)
                || q.tag_id.as_ref().is_some_and(|id| {
                    !t["tagIds"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|v| v == id))
                })
            {
                continue;
            }
            let due = date(t, "dueDay", "dueWithTime");
            let deadline = date(t, "deadlineDay", "deadlineWithTime");
            if today && !due.is_some_and(|v| v <= now) && !deadline.is_some_and(|v| v <= now) {
                continue;
            }
            let day = if history {
                t["doneOn"].as_i64().and_then(local)
            } else {
                due
            };
            if q.from.is_some_and(|f| day < Some(f))
                || q.to.is_some_and(|v| day.is_none_or(|d| d > v))
            {
                continue;
            }
            if !needle.is_empty()
                && !["title", "notes"].iter().any(|k| {
                    t[*k]
                        .as_str()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&needle)
                })
            {
                continue;
            }
            rows.push((
                t[if history { "doneOn" } else { "created" }].as_i64(),
                id,
                old,
            ))
        }
        rows.sort_unstable_by_key(|(time, id, _)| (std::cmp::Reverse(*time), *id));
        let total = rows.len();
        let items = rows
            .into_iter()
            .skip(q.offset.unwrap_or(0))
            .take(q.limit.unwrap_or(30).min(100))
            .map(|(_, id, old)| -> Result<V> {
                let t = lookup(id)?;
                let mut v = serde_json::Map::new();
                for k in [
                    "id",
                    "title",
                    "projectId",
                    "parentId",
                    "dueDay",
                    "dueWithTime",
                    "deadlineDay",
                    "deadlineWithTime",
                    "isDone",
                    "doneOn",
                    "repeatCfgId",
                    "tagIds",
                ] {
                    if !t[k].is_null() {
                        v.insert(k.into(), t[k].clone());
                    }
                }
                v.insert("archived".into(), json!(old));
                Ok(V::Object(v))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"total":total,"items":items}))
    }
}
fn title(s: &str) -> Result<&str> {
    let s = s.trim();
    ensure!(!s.is_empty() && s.len() <= 500, "invalid title");
    Ok(s)
}
fn uid() -> String {
    Uuid::new_v4().simple().to_string()[..21].into()
}
impl View {
    pub fn plan(&self, cmd: Mutation, now: i64) -> Result<Event> {
        use Mutation::*;
        let fresh = uid();
        let task = |id: &str| self.tasks().get(id).context("no active task");
        let validate_tags = |ids: &[String]| -> Result<()> {
            let mut seen = std::collections::HashSet::new();
            ensure!(
                ids.iter()
                    .all(|id| id != "TODAY" && self.tags().contains_key(id) && seen.insert(id)),
                "invalid tag IDs"
            );
            Ok(())
        };
        let make = |name: &str, notes: Option<String>, pid: &str| -> Result<V> {
            ensure!(
                self.projects()
                    .get(pid)
                    .is_some_and(|p| p["isArchived"] != true),
                "unknown or archived project"
            );
            Ok(json!({
                "id": fresh, "title": title(name)?, "notes": notes.unwrap_or_default(),
                "projectId": pid, "tagIds": [], "subTaskIds": [],
                "created": now, "isDone": false, "attachments": [],
                "timeSpent": 0, "timeEstimate": 0, "timeSpentOnDay": {}
            }))
        };
        let update = |id: String, changes: V| Event {
            code: "HU",
            kind: "UPD",
            entity: "TASK",
            payload: json!({"task":{"id":id,"changes":changes}}),
            target: id,
        };
        let project = matches!(&cmd, Project(_));
        Ok(match cmd {
            Create(c) => {
                let pid = c.project_id.as_deref().unwrap_or("INBOX_PROJECT");
                let mut t = make(&c.title, c.notes, pid)?;
                if let Some(d) = c.due_day {
                    t["dueDay"] = json!(d)
                }
                if let Some(ids) = c.tag_ids {
                    validate_tags(&ids)?;
                    t["tagIds"] = json!(ids)
                }
                Event {
                    code: "HA",
                    entity: "TASK",
                    target: fresh,
                    kind: "CRT",
                    payload: json!({"task":t,"workContextId":pid,"workContextType":"PROJECT","isAddToBottom":true,"isAddToBacklog":false}),
                }
            }
            Sub(s) => {
                let parent = task(&s.parent_id)?;
                ensure!(
                    parent["parentId"].is_null()
                        && parent["isDone"] != true
                        && parent["repeatCfgId"].is_null(),
                    "requires an open non-recurring parent"
                );
                let mut t = make(
                    &s.title,
                    s.notes,
                    parent["projectId"].as_str().context("project")?,
                )?;
                t["parentId"] = json!(s.parent_id);
                Event {
                    code: "TA",
                    entity: "TASK",
                    target: fresh,
                    kind: "CRT",
                    payload: json!({"task":t,"parentId":s.parent_id}),
                }
            }
            Move(m) => {
                let t = task(&m.id)?;
                ensure!(
                    t["parentId"].is_null()
                        && t["repeatCfgId"].is_null()
                        && self
                            .projects()
                            .get(&m.project_id)
                            .is_some_and(|p| p["isArchived"] != true),
                    "move needs a root task and active project"
                );
                let mut copy = t.clone();
                copy["subTasks"] = json!(
                    t["subTaskIds"]
                        .as_array()
                        .context("steps")?
                        .iter()
                        .map(|k| task(k.as_str().context("id")?))
                        .collect::<Result<Vec<_>>>()?
                );
                Event {
                    code: "HMP",
                    entity: "TASK",
                    kind: "UPD",
                    target: m.id,
                    payload: json!({"task":copy,"targetProjectId":m.project_id}),
                }
            }
            Repeat(r) => {
                let t = task(&r.id)?;
                ensure!(
                    t["repeatCfgId"].is_null()
                        && t["parentId"].is_null()
                        && t["isDone"] != true
                        && t["dueWithTime"].is_null(),
                    "requires open root with untimed due day and no repeat rule"
                );
                let start = t["dueDay"]
                    .as_str()
                    .context("schedule the first day before adding a repeat")?
                    .parse::<NaiveDate>()?;
                let every = r.every.unwrap_or(1);
                ensure!((1..=365).contains(&every), "invalid interval");
                let start_ms = start
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_utc()
                    .timestamp_millis()
                    - 28_800_000;
                let mut rule = json!({
                    "id": fresh, "projectId": t["projectId"], "title": t["title"],
                    "notes": t["notes"].as_str().unwrap_or_default(), "tagIds": t["tagIds"],
                    "order": 0, "isPaused": false, "quickSetting": "CUSTOM",
                    "repeatCycle": r.cycle, "repeatEvery": every,
                    "lastTaskCreationDay": start, "lastTaskCreation": start_ms,
                    "startDate": start, "waitForCompletion": true,
                    "repeatFromCompletionDate": false, "skipOverdue": true,
                    "shouldInheritSubtasks": true
                });
                rule[start.format("%A").to_string().to_lowercase()] = json!(true);
                Event {
                    code: "RA",
                    entity: "TASK_REPEAT_CFG",
                    kind: "CRT",
                    target: fresh,
                    payload: json!({"taskId":r.id,"taskRepeatCfg":rule}),
                }
            }
            Pause(p) => {
                ensure!(self.repeats().contains_key(&p.id), "unknown rule");
                Event {
                    code: "RU",
                    entity: "TASK_REPEAT_CFG",
                    kind: "UPD",
                    target: p.id.clone(),
                    payload: json!({"taskRepeatCfg":{"id":p.id,"changes":{"isPaused":p.paused}}}),
                }
            }
            Remove(r, archive) => {
                let t = task(&r.id)?;
                ensure!(
                    r.confirm
                        && t["parentId"].is_null()
                        && t["repeatCfgId"].is_null()
                        && t["subTaskIds"].as_array().is_some_and(Vec::is_empty),
                    "requires confirm=true and independent task"
                );
                ensure!(
                    !archive || t["isDone"] == true,
                    "only completed tasks can be archived"
                );
                let mut copy = t.clone();
                copy["subTasks"] = json!([]);
                Event {
                    code: if archive { "HX" } else { "HD" },
                    entity: "TASK",
                    kind: if archive { "UPD" } else { "DEL" },
                    target: r.id,
                    payload: if archive {
                        json!({"tasks":[copy]})
                    } else {
                        json!({"task":copy})
                    },
                }
            }
            Done(Id { id }, done) => {
                let t = task(&id)?;
                if let Some(pid) = t["parentId"].as_str() {
                    let parent = task(pid)?;
                    ensure!(
                        parent["isDone"] != true
                            && parent["repeatCfgId"].is_null()
                            && parent["subTaskIds"]
                                .as_array()
                                .is_some_and(|ids| ids.iter().any(|k| k == &id)),
                        "step needs an open non-recurring parent"
                    );
                }
                ensure!(
                    (t["repeatCfgId"].is_null()
                        || done
                            && t["repeatCfgId"]
                                .as_str()
                                .and_then(|id| self.repeats().get(id))
                                .is_some_and(|r| r["repeatFromCompletionDate"] != true))
                        && t["subTaskIds"].as_array().is_some_and(Vec::is_empty),
                    "completion with dependent tasks or repeat rules not supported"
                );
                ensure!(t["isDone"] != done, "already in requested state");
                update(
                    id,
                    if done {
                        json!({"isDone":true,"doneOn":now})
                    } else {
                        json!({"isDone":false})
                    },
                )
            }
            Edit(e) => {
                let t = task(&e.id)?;
                let mut changes = json!({});
                if let Some(s) = e.title {
                    changes["title"] = json!(title(&s)?)
                }
                if let Some(s) = e.notes {
                    changes["notes"] = json!(s)
                }
                if let Some(ids) = e.tag_ids {
                    ensure!(t["parentId"].is_null(), "tag parent instead");
                    validate_tags(&ids)?;
                    changes["tagIds"] = json!(ids)
                }
                if e.due_day.is_some() || e.clear_day == Some(true) {
                    ensure!(
                        t["dueWithTime"].is_null()
                            && t["remindAt"].is_null()
                            && t["repeatCfgId"].is_null()
                            && !(e.due_day.is_some() && e.clear_day == Some(true)),
                        "invalid or timed/recurring schedule"
                    );
                    changes["dueDay"] = json!(e.due_day)
                }
                ensure!(changes != json!({}), "no changes");
                update(e.id, changes)
            }
            Project(Named { title: name }) | Tag(Named { title: name }) => {
                let name = title(&name)?;
                let collection = if project {
                    self.projects()
                } else {
                    self.tags()
                };
                ensure!(
                    !collection.values().any(|v| v["title"] == name),
                    "name already exists"
                );
                let mut item = json!({
                    "id": fresh, "title": name, "taskIds": [], "created": now,
                    "theme": {
                        "primary": "#607d8b", "accent": "#ff4081", "warn": "#e91e63",
                        "isAutoContrast": true
                    },
                    "advancedCfg": {
                        "worklogExportSettings": {
                            "cols": ["DATE","START","END","TIME_CLOCK","TITLES_INCLUDING_SUB"],
                            "roundWorkTimeTo": null, "roundStartTimeTo": null,
                            "roundEndTimeTo": null, "groupBy": "DATE", "separateTasksBy": ""
                        }
                    },
                    "workStart": {}, "workEnd": {}, "breakNr": {}, "breakTime": {}
                });
                if project {
                    item["backlogTaskIds"] = json!([]);
                    item["noteIds"] = json!([]);
                    item["isArchived"] = json!(false);
                    item["isHiddenFromMenu"] = json!(false);
                }
                Event {
                    code: if project { "PA" } else { "GA" },
                    entity: if project { "PROJECT" } else { "TAG" },
                    kind: "CRT",
                    target: fresh,
                    payload: if project {
                        json!({"project":item})
                    } else {
                        json!({"tag":item})
                    },
                }
            }
        })
    }
}
