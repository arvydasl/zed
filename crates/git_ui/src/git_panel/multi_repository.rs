use super::*;
use gpui::{ListAlignment, ListOffset, ListState, list};
use std::collections::BTreeSet;
use ui::{CommonAnimationExt as _, Disclosure};

const MULTI_REPOSITORY_STATE_KEY_SUFFIX: &str = "multi-repository";
const SECTION_COMMIT_EDITOR_MIN_LINES: usize = 2;
const SECTION_COMMIT_EDITOR_MAX_LINES: usize = 6;
const SHORT_SHA_LENGTH: usize = 8;

/// A repository is identified by its working directory rather than by its
/// entity or `RepositoryId`: both change when a folder leaves the workspace
/// and comes back, while linked worktrees that share one Git database still
/// have distinct working directories.
pub(super) type RepositoryKey = Arc<Path>;

fn repository_key_string(key: &RepositoryKey) -> String {
    key.to_string_lossy().into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ChangeGroup {
    Conflicts,
    Staged,
    Changes,
    Untracked,
}

impl ChangeGroup {
    fn title(self) -> &'static str {
        match self {
            ChangeGroup::Conflicts => "Conflicts",
            ChangeGroup::Staged => "Staged",
            ChangeGroup::Changes => "Changes",
            ChangeGroup::Untracked => "Untracked",
        }
    }

    fn diff_base(self) -> DiffBase {
        match self {
            ChangeGroup::Staged => DiffBase::Staged,
            ChangeGroup::Changes => DiffBase::Index,
            ChangeGroup::Conflicts | ChangeGroup::Untracked => DiffBase::Head,
        }
    }

    /// Rows of the staged group are unstaged by their primary action, rows of
    /// every other group are staged.
    fn primary_action_stages(self) -> bool {
        self != ChangeGroup::Staged
    }
}

pub(super) struct RepositorySection {
    pub(super) key: RepositoryKey,
    pub(super) repository: Entity<Repository>,
    pub(super) display_name: SharedString,
    groups: Vec<(ChangeGroup, Vec<GitStatusEntry>)>,
    /// A partially staged file is listed in two groups but counted once.
    change_count: usize,
}

impl RepositorySection {
    fn new(repository: &Entity<Repository>, display_name: SharedString, cx: &App) -> Self {
        let snapshot = repository.read(cx);
        let mut conflicts = Vec::new();
        let mut staged = Vec::new();
        let mut changes = Vec::new();
        let mut untracked = Vec::new();
        let mut change_count = 0;

        for status_entry in snapshot.cached_status() {
            change_count += 1;
            let status = status_entry.status;
            let staging = status.staging();
            let entry = |diff_stat| GitStatusEntry {
                repo_path: status_entry.repo_path.clone(),
                status,
                staging,
                diff_stat,
            };

            // Staging an unresolved conflict marks it as resolved, so these
            // files stay out of the groups that have bulk actions.
            if status.is_conflicted() {
                conflicts.push(entry(status_entry.diff_stat));
                continue;
            }
            if staging.has_staged() {
                staged.push(entry(status_entry.staged_diff_stat));
            }
            if staging.has_unstaged() {
                if status.is_untracked() {
                    untracked.push(entry(status_entry.diff_stat));
                } else {
                    changes.push(entry(status_entry.unstaged_diff_stat));
                }
            }
        }

        let groups = [
            (ChangeGroup::Conflicts, conflicts),
            (ChangeGroup::Staged, staged),
            (ChangeGroup::Changes, changes),
            (ChangeGroup::Untracked, untracked),
        ]
        .into_iter()
        .filter(|(_, entries)| !entries.is_empty())
        .collect();

        Self {
            key: snapshot.work_directory_abs_path.clone(),
            repository: repository.clone(),
            display_name,
            groups,
            change_count,
        }
    }

    fn entries(&self, group: ChangeGroup) -> &[GitStatusEntry] {
        self.groups
            .iter()
            .find(|(candidate, _)| *candidate == group)
            .map(|(_, entries)| entries.as_slice())
            .unwrap_or_default()
    }

    fn paths(&self, group: ChangeGroup) -> Vec<RepoPath> {
        self.entries(group)
            .iter()
            .map(|entry| entry.repo_path.clone())
            .collect()
    }

    fn has_staged_changes(&self) -> bool {
        !self.entries(ChangeGroup::Staged).is_empty()
    }

    fn has_unresolved_conflicts(&self) -> bool {
        !self.entries(ChangeGroup::Conflicts).is_empty()
    }

    fn stageable_paths(&self) -> Vec<RepoPath> {
        let mut paths = self.paths(ChangeGroup::Changes);
        paths.extend(self.paths(ChangeGroup::Untracked));
        paths
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SectionNotice {
    EmptyMessage,
    NothingStaged,
    UnresolvedConflicts,
    Error(SharedString),
}

impl SectionNotice {
    fn message(&self) -> SharedString {
        match self {
            SectionNotice::EmptyMessage => "Enter a commit message before committing.".into(),
            SectionNotice::NothingStaged => {
                "No staged changes. Stage the changes you want to commit.".into()
            }
            SectionNotice::UnresolvedConflicts => {
                "Resolve the conflicts and stage those files before committing.".into()
            }
            SectionNotice::Error(message) => message.clone(),
        }
    }

    fn is_error(&self) -> bool {
        matches!(self, SectionNotice::Error(_))
    }
}

#[derive(Default)]
struct SectionState {
    collapsed: bool,
    collapsed_groups: HashSet<ChangeGroup>,
    commit_editor: Option<Entity<Editor>>,
    opening_commit_buffer: Option<Task<()>>,
    pending_commit: Option<Task<()>>,
    pending_remote_operation: Option<RemoteOperationKind>,
    notice: Option<SectionNotice>,
    _subscriptions: Vec<Subscription>,
}

impl SectionState {
    fn restored(restored: Option<&SerializedMultiRepository>, key: &RepositoryKey) -> Self {
        let mut state = Self::default();
        if let Some(restored) = restored {
            state.apply_restored(restored, key);
        }
        state
    }

    fn apply_restored(&mut self, restored: &SerializedMultiRepository, key: &RepositoryKey) {
        let key = repository_key_string(key);
        self.collapsed = restored.collapsed_repositories.contains(&key);
        self.collapsed_groups = restored
            .collapsed_groups
            .get(&key)
            .map(|groups| groups.iter().copied().collect())
            .unwrap_or_default();
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct SerializedMultiRepository {
    #[serde(default)]
    collapsed_repositories: BTreeSet<String>,
    #[serde(default)]
    collapsed_groups: BTreeMap<String, BTreeSet<ChangeGroup>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RowKind {
    Header,
    CommitEditor,
    Notice,
    Clean,
    Group(ChangeGroup),
    File(ChangeGroup, GitStatusEntry),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    section: usize,
    kind: RowKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RowKeyKind {
    Header,
    CommitEditor,
    Notice,
    Clean,
    Group(ChangeGroup),
    File(ChangeGroup, RepoPath),
}

impl RowKeyKind {
    fn is_selectable(&self) -> bool {
        matches!(
            self,
            RowKeyKind::Header | RowKeyKind::Group(_) | RowKeyKind::File(_, _)
        )
    }
}

/// Identifies a row across rebuilds of the list, so the selection and the
/// scroll position survive status updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RowKey {
    pub(super) repository: RepositoryKey,
    pub(super) kind: RowKeyKind,
}

pub(super) struct MultiRepositoryState {
    sections: Vec<RepositorySection>,
    section_states: HashMap<RepositoryKey, SectionState>,
    rows: Vec<Row>,
    row_keys: Vec<RowKey>,
    list_state: ListState,
    selected: Option<RowKey>,
    /// The repository that keyboard actions apply to. It only changes when
    /// the user interacts with a section, never because the workspace's
    /// active repository changed.
    target: Option<RepositoryKey>,
    enabled: bool,
    rows_need_splice: bool,
    restored: Option<SerializedMultiRepository>,
    update_task: Task<()>,
    pending_serialization: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl MultiRepositoryState {
    pub(super) fn new() -> Self {
        Self {
            sections: Vec::new(),
            section_states: HashMap::default(),
            rows: Vec::new(),
            row_keys: Vec::new(),
            list_state: ListState::new(0, ListAlignment::Top, px(1000.)),
            selected: None,
            target: None,
            enabled: false,
            rows_need_splice: false,
            restored: None,
            update_task: Task::ready(()),
            pending_serialization: Task::ready(()),
            _subscriptions: Vec::new(),
        }
    }

    fn section(&self, key: &RepositoryKey) -> Option<&RepositorySection> {
        self.sections.iter().find(|section| &section.key == key)
    }

    fn section_entry(
        &self,
        key: &RepositoryKey,
        group: ChangeGroup,
        path: &RepoPath,
    ) -> Option<GitStatusEntry> {
        self.section(key)?
            .entries(group)
            .iter()
            .find(|entry| &entry.repo_path == path)
            .cloned()
    }

    fn row_index(&self, key: &RowKey) -> Option<usize> {
        self.row_keys.iter().position(|candidate| candidate == key)
    }

    fn selected_row_index(&self) -> Option<usize> {
        self.row_index(self.selected.as_ref()?)
    }

    fn is_selected(&self, repository: &RepositoryKey, kind: &RowKeyKind) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|selected| &selected.repository == repository && &selected.kind == kind)
    }

    fn rebuild_rows(&mut self) {
        let mut rows = Vec::new();
        let mut row_keys = Vec::new();
        let mut push = |section: usize, key: &RepositoryKey, kind: RowKind| {
            let key_kind = match &kind {
                RowKind::Header => RowKeyKind::Header,
                RowKind::CommitEditor => RowKeyKind::CommitEditor,
                RowKind::Notice => RowKeyKind::Notice,
                RowKind::Clean => RowKeyKind::Clean,
                RowKind::Group(group) => RowKeyKind::Group(*group),
                RowKind::File(group, entry) => RowKeyKind::File(*group, entry.repo_path.clone()),
            };
            row_keys.push(RowKey {
                repository: key.clone(),
                kind: key_kind,
            });
            rows.push(Row { section, kind });
        };

        for (index, section) in self.sections.iter().enumerate() {
            push(index, &section.key, RowKind::Header);
            let Some(state) = self.section_states.get(&section.key) else {
                continue;
            };
            if state.collapsed {
                continue;
            }
            push(index, &section.key, RowKind::CommitEditor);
            if state.notice.is_some() {
                push(index, &section.key, RowKind::Notice);
            }
            if section.groups.is_empty() {
                push(index, &section.key, RowKind::Clean);
                continue;
            }
            for (group, entries) in &section.groups {
                push(index, &section.key, RowKind::Group(*group));
                if state.collapsed_groups.contains(group) {
                    continue;
                }
                for entry in entries {
                    push(index, &section.key, RowKind::File(*group, entry.clone()));
                }
            }
        }

        self.rows = rows;
        self.row_keys = row_keys;
    }

    fn serialized(&self) -> SerializedMultiRepository {
        // Start from what was restored so repositories that are not part of
        // the workspace right now keep their state.
        let mut serialized = self.restored.clone().unwrap_or_default();
        for (key, state) in &self.section_states {
            let key = repository_key_string(key);
            if state.collapsed {
                serialized.collapsed_repositories.insert(key.clone());
            } else {
                serialized.collapsed_repositories.remove(&key);
            }
            if state.collapsed_groups.is_empty() {
                serialized.collapsed_groups.remove(&key);
            } else {
                serialized
                    .collapsed_groups
                    .insert(key, state.collapsed_groups.iter().copied().collect());
            }
        }
        serialized
    }
}

fn branch_label(branch: Option<&Branch>, head_commit: Option<&CommitDetails>) -> SharedString {
    match (branch, head_commit) {
        (Some(branch), _) => branch.name().to_owned().into(),
        (None, Some(commit)) => format!(
            "{} (detached)",
            commit
                .sha
                .chars()
                .take(SHORT_SHA_LENGTH)
                .collect::<String>()
        )
        .into(),
        (None, None) => "no branch".into(),
    }
}

async fn pick_section_remote(
    repository: &Entity<Repository>,
    workspace: WeakEntity<Workspace>,
    branch_name: Option<String>,
    is_push: bool,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<Option<Remote>> {
    let remotes = repository
        .update(cx, |repository, _| {
            repository.get_remotes(branch_name, is_push)
        })
        .await??;
    if remotes.is_empty() {
        anyhow::bail!("No remote is configured for this repository");
    }
    let names = remotes
        .iter()
        .map(|remote| remote.name.clone())
        .collect::<Vec<_>>();
    let prompt = if is_push {
        "Pick which remote to push to"
    } else {
        "Pick which remote to pull from"
    };
    let selection = cx
        .update(|window, cx| picker_prompt::prompt(prompt, names, workspace, window, cx))?
        .await;
    Ok(selection.and_then(|index| remotes.into_iter().nth(index)))
}

impl GitPanel {
    pub(super) fn is_multi_repository_mode(&self, cx: &App) -> bool {
        GitPanelSettings::get_global(cx).multi_repository_view
            && self
                .project
                .read(cx)
                .git_store()
                .read(cx)
                .repositories()
                .len()
                > 1
    }

    fn shows_multi_repository_view(&self, cx: &App) -> bool {
        self.active_tab == GitPanelTab::Changes
            && self.multi_repository.enabled
            && self.is_multi_repository_mode(cx)
    }

    /// The number of changed files across all repositories while the
    /// multi-repository view is in use.
    pub(super) fn multi_repository_changes_count(&self, cx: &App) -> Option<usize> {
        (self.multi_repository.enabled && self.is_multi_repository_mode(cx)).then(|| {
            self.multi_repository
                .sections
                .iter()
                .map(|section| section.change_count)
                .sum()
        })
    }

    /// The classic commit editor is not rendered in the multi-repository
    /// view, so the panel must not hand focus to it.
    pub(super) fn multi_repository_activation_focus_handle(&self, cx: &App) -> Option<FocusHandle> {
        self.shows_multi_repository_view(cx)
            .then(|| self.focus_handle.clone())
    }

    pub(super) fn init_multi_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let git_store = self.project.read(cx).git_store().clone();
        let git_store_subscription = cx.subscribe_in(
            &git_store,
            window,
            |this, _, event, window, cx| match event {
                GitStoreEvent::RepositoryUpdated(
                    _,
                    RepositoryEvent::StatusesChanged
                    | RepositoryEvent::HeadChanged
                    | RepositoryEvent::BranchListChanged,
                    _,
                )
                | GitStoreEvent::RepositoryAdded
                | GitStoreEvent::RepositoryRemoved(_) => {
                    this.schedule_multi_repository_update(window, cx);
                }
                _ => {}
            },
        );

        let mut was_multi_repository_view = GitPanelSettings::get_global(cx).multi_repository_view;
        let settings_subscription =
            cx.observe_global_in::<SettingsStore>(window, move |this, window, cx| {
                let multi_repository_view = GitPanelSettings::get_global(cx).multi_repository_view;
                if multi_repository_view != was_multi_repository_view {
                    was_multi_repository_view = multi_repository_view;
                    this.update_multi_repository(window, cx);
                }
            });

        self.multi_repository._subscriptions = vec![git_store_subscription, settings_subscription];
        self.load_multi_repository_state(window, cx);
        self.schedule_multi_repository_update(window, cx);
    }

    fn multi_repository_serialization_key(&self, cx: &App) -> Option<String> {
        let key = self
            .workspace
            .read_with(cx, |workspace, _| Self::serialization_key(workspace))
            .ok()
            .flatten()?;
        Some(format!("{key}-{MULTI_REPOSITORY_STATE_KEY_SUFFIX}"))
    }

    fn load_multi_repository_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kvp = KeyValueStore::global(cx);
        cx.spawn_in(window, async move |this, cx| {
            // The workspace is still being updated while the panel is
            // constructed, so its key can only be read from here.
            let key = this
                .update(cx, |this, cx| this.multi_repository_serialization_key(cx))
                .ok()
                .flatten()?;
            let serialized = cx
                .background_spawn(async move { kvp.read_kvp(&key) })
                .await
                .context("loading multi-repository git panel state")
                .log_err()
                .flatten()?;
            let restored = serde_json::from_str::<SerializedMultiRepository>(&serialized)
                .context("parsing multi-repository git panel state")
                .log_err()?;
            this.update_in(cx, |this, window, cx| {
                for (key, state) in &mut this.multi_repository.section_states {
                    state.apply_restored(&restored, key);
                }
                this.multi_repository.restored = Some(restored);
                this.update_multi_repository(window, cx);
            })
            .ok()
        })
        .detach();
    }

    fn serialize_multi_repository(&mut self, cx: &mut Context<Self>) {
        let serialized = self.multi_repository.serialized();
        let kvp = KeyValueStore::global(cx);
        self.multi_repository.pending_serialization = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SERIALIZATION_THROTTLE_TIME)
                .await;
            let Some(key) = this
                .update(cx, |this, cx| this.multi_repository_serialization_key(cx))
                .ok()
                .flatten()
            else {
                return;
            };
            cx.background_spawn(
                async move {
                    kvp.write_kvp(key, serde_json::to_string(&serialized)?)
                        .await?;
                    anyhow::Ok(())
                }
                .log_err(),
            )
            .await;
        });
    }

    pub(super) fn schedule_multi_repository_update(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.multi_repository.update_task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(UPDATE_DEBOUNCE).await;
            this.update_in(cx, |this, window, cx| {
                this.update_multi_repository(window, cx);
            })
            .ok();
        });
    }

    /// Rebuilds the sections from the repositories of the workspace.
    pub(super) fn update_multi_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_multi_repository_mode(cx) {
            if self.multi_repository.enabled {
                self.multi_repository.enabled = false;
                cx.notify();
            }
            return;
        }
        self.multi_repository.enabled = true;

        let git_store = self.project.read(cx).git_store().clone();
        let display_names = git_store.read(cx).display_names(cx);
        let mut sections = git_store
            .read(cx)
            .repositories()
            .values()
            .map(|repository| {
                let snapshot = repository.read(cx);
                let display_name = display_names
                    .get(&snapshot.id)
                    .cloned()
                    .unwrap_or_else(|| snapshot.display_name());
                RepositorySection::new(repository, display_name, cx)
            })
            .collect::<Vec<_>>();
        sections.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
                .then_with(|| a.key.cmp(&b.key))
        });

        let present = sections
            .iter()
            .map(|section| section.key.clone())
            .collect::<HashSet<_>>();
        let removed = self
            .multi_repository
            .section_states
            .keys()
            .filter(|key| !present.contains(*key))
            .cloned()
            .collect::<Vec<_>>();
        for key in removed {
            self.forget_repository_section(&key, cx);
        }

        for section in &sections {
            if !self
                .multi_repository
                .section_states
                .contains_key(&section.key)
            {
                let state =
                    SectionState::restored(self.multi_repository.restored.as_ref(), &section.key);
                self.multi_repository
                    .section_states
                    .insert(section.key.clone(), state);
            }
        }
        self.multi_repository.sections = sections;

        let target_is_present = self
            .multi_repository
            .target
            .as_ref()
            .is_some_and(|target| present.contains(target));
        if !target_is_present {
            self.multi_repository.target = self
                .project
                .read(cx)
                .active_repository(cx)
                .map(|repository| repository.read(cx).work_directory_abs_path.clone())
                .filter(|key| present.contains(key));
        }

        let keys = self
            .multi_repository
            .sections
            .iter()
            .map(|section| section.key.clone())
            .collect::<Vec<_>>();
        for key in keys {
            self.ensure_section_commit_editor(&key, window, cx);
        }

        self.sync_multi_repository_rows(cx);
    }

    /// Keeps the draft of a repository that left the workspace, so it comes
    /// back if the folder is added again or the workspace is restored.
    fn forget_repository_section(&mut self, key: &RepositoryKey, cx: &mut Context<Self>) {
        let Some(state) = self.multi_repository.section_states.get_mut(key) else {
            return;
        };
        let commit_editor = state.commit_editor.take();
        state.opening_commit_buffer = None;
        state.pending_commit = None;
        state.pending_remote_operation = None;
        state.notice = None;
        state._subscriptions.clear();

        if let Some(commit_editor) = commit_editor {
            let message = commit_editor.read(cx).text(cx);
            if !message.trim().is_empty() {
                self.pending_commit_message_restores.insert(
                    repository_key_string(key),
                    SerializedCommitMessage {
                        message: Some(message),
                        original_message: None,
                        amend_pending: false,
                    },
                );
                self.serialize(cx);
            }
        }
        if self.multi_repository.target.as_ref() == Some(key) {
            self.multi_repository.target = None;
        }
    }

    fn sync_multi_repository_rows(&mut self, cx: &mut Context<Self>) {
        let editor_focus_handles = self
            .multi_repository
            .section_states
            .iter()
            .filter_map(|(key, state)| {
                let editor = state.commit_editor.as_ref()?;
                Some((key.clone(), editor.focus_handle(cx)))
            })
            .collect::<HashMap<_, _>>();

        let state = &mut self.multi_repository;
        let previous_row_keys = std::mem::take(&mut state.row_keys);
        let scroll_top = state.list_state.logical_scroll_top();
        let scroll_anchor = previous_row_keys.get(scroll_top.item_ix).cloned();
        state.rebuild_rows();

        if state.rows_need_splice || state.row_keys != previous_row_keys {
            state.rows_need_splice = false;
            // A focused commit editor has to stay rendered while it is
            // scrolled out of view, or it would stop receiving key presses.
            let focus_handles = state
                .row_keys
                .iter()
                .map(|key| match key.kind {
                    RowKeyKind::CommitEditor => editor_focus_handles.get(&key.repository).cloned(),
                    _ => None,
                })
                .collect::<Vec<_>>();
            state
                .list_state
                .splice_focusable(0..state.list_state.item_count(), focus_handles);
            if let Some(item_ix) = scroll_anchor.and_then(|anchor| state.row_index(&anchor)) {
                state.list_state.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: scroll_top.offset_in_item,
                });
            }
        }

        if let Some(selected) = state.selected.clone()
            && state.row_index(&selected).is_none()
        {
            let header = RowKey {
                repository: selected.repository,
                kind: RowKeyKind::Header,
            };
            state.selected = state.row_index(&header).is_some().then_some(header);
        }
        cx.notify();
    }

    fn ensure_section_commit_editor(
        &mut self,
        key: &RepositoryKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repository) = self.section_repository(key) else {
            return;
        };
        let Some(state) = self.multi_repository.section_states.get(key) else {
            return;
        };
        if state.collapsed || state.commit_editor.is_some() || state.opening_commit_buffer.is_some()
        {
            return;
        }

        let (languages, buffer_store) = {
            let project = self.project.read(cx);
            (project.languages().clone(), project.buffer_store().clone())
        };
        let load_buffer = repository.update(cx, |repository, cx| {
            repository.open_commit_buffer(Some(languages), buffer_store, cx)
        });
        let task = cx.spawn_in(window, {
            let key = key.clone();
            async move |this, cx| {
                let buffer = load_buffer.await.log_err().flatten();
                this.update_in(cx, |this, window, cx| {
                    this.attach_section_commit_editor(&key, buffer, window, cx);
                })
                .ok();
            }
        });
        if let Some(state) = self.multi_repository.section_states.get_mut(key) {
            state.opening_commit_buffer = Some(task);
        }
    }

    fn attach_section_commit_editor(
        &mut self,
        key: &RepositoryKey,
        buffer: Option<Entity<Buffer>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let display_name = self.section_display_name(key);
        let Some(buffer) = buffer else {
            if let Some(state) = self.multi_repository.section_states.get_mut(key) {
                state.opening_commit_buffer = None;
            }
            return;
        };

        // A pending amend belongs to the single-repository view, which
        // restores it once this repository becomes the active one.
        let key_string = repository_key_string(key);
        let restores_plain_draft = self
            .pending_commit_message_restores
            .get(&key_string)
            .is_some_and(|draft| !draft.amend_pending && draft.original_message.is_none());
        if restores_plain_draft
            && let Some(draft) = self.pending_commit_message_restores.remove(&key_string)
            && let Some(message) = draft.message
            && buffer.read(cx).text().trim().is_empty()
        {
            buffer.update(cx, |buffer, cx| buffer.set_text(message, cx));
        }

        let project = self.project.clone();
        let placeholder = SharedString::from(format!("Commit message for {display_name}"));
        let editor = cx.new(|cx| {
            let mut editor =
                commit_message_editor(buffer.clone(), Some(placeholder), project, true, window, cx);
            editor.set_mode(EditorMode::AutoHeight {
                min_lines: SECTION_COMMIT_EDITOR_MIN_LINES,
                max_lines: Some(SECTION_COMMIT_EDITOR_MAX_LINES),
            });
            editor
        });
        let buffer_subscription = cx.subscribe(&buffer, {
            let key = key.clone();
            move |this, _, event, cx| {
                if matches!(event, BufferEvent::Edited { .. }) {
                    this.section_commit_message_edited(&key, cx);
                }
            }
        });
        let focus_subscription = cx.on_focus(&editor.focus_handle(cx), window, {
            let key = key.clone();
            move |this, _, cx| this.set_multi_repository_target(&key, cx)
        });

        let Some(state) = self.multi_repository.section_states.get_mut(key) else {
            return;
        };
        state.commit_editor = Some(editor);
        state.opening_commit_buffer = None;
        state._subscriptions = vec![buffer_subscription, focus_subscription];
        self.multi_repository.rows_need_splice = true;
        self.sync_multi_repository_rows(cx);
    }

    fn section_commit_message_edited(&mut self, key: &RepositoryKey, cx: &mut Context<Self>) {
        let editor_row = self.multi_repository.row_index(&RowKey {
            repository: key.clone(),
            kind: RowKeyKind::CommitEditor,
        });
        if let Some(editor_row) = editor_row {
            self.multi_repository
                .list_state
                .remeasure_items(editor_row..editor_row + 1);
        }
        let clears_notice = self
            .multi_repository
            .section_states
            .get(key)
            .is_some_and(|state| state.notice == Some(SectionNotice::EmptyMessage));
        if clears_notice {
            self.set_section_notice(key, None, cx);
        }
        self.serialize(cx);
        cx.notify();
    }

    fn section_repository(&self, key: &RepositoryKey) -> Option<Entity<Repository>> {
        self.multi_repository
            .section(key)
            .map(|section| section.repository.clone())
    }

    fn section_display_name(&self, key: &RepositoryKey) -> SharedString {
        self.multi_repository
            .section(key)
            .map(|section| section.display_name.clone())
            .unwrap_or_else(|| repository_key_string(key).into())
    }

    fn set_section_notice(
        &mut self,
        key: &RepositoryKey,
        notice: Option<SectionNotice>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.multi_repository.section_states.get_mut(key) else {
            return;
        };
        if state.notice != notice {
            state.notice = notice;
            self.sync_multi_repository_rows(cx);
        }
    }

    fn section_operation_failed(
        &mut self,
        key: &RepositoryKey,
        action: &'static str,
        error: anyhow::Error,
        cx: &mut Context<Self>,
    ) {
        let message = format!("git {action} failed: {}", error.to_string().trim());
        self.set_section_notice(key, Some(SectionNotice::Error(message.into())), cx);
        self.show_error_toast(action, error, cx);
    }

    fn set_multi_repository_target(&mut self, key: &RepositoryKey, cx: &mut Context<Self>) {
        if self.multi_repository.target.as_ref() == Some(key) {
            return;
        }
        self.multi_repository.target = Some(key.clone());
        // The rest of the workspace (title bar, History tab, project diff)
        // follows the repository the user is working with here.
        if let Some(repository) = self.section_repository(key) {
            repository.update(cx, |repository, cx| repository.set_as_active_repository(cx));
        }
        cx.notify();
    }

    fn focused_commit_editor_key(&self, window: &Window, cx: &App) -> Option<RepositoryKey> {
        self.multi_repository
            .section_states
            .iter()
            .find(|(_, state)| {
                state
                    .commit_editor
                    .as_ref()
                    .is_some_and(|editor| editor.focus_handle(cx).is_focused(window))
            })
            .map(|(key, _)| key.clone())
    }

    /// The repository a keyboard action applies to: the one whose commit
    /// editor has focus, otherwise the section the user last interacted with.
    fn multi_repository_action_target(&self, window: &Window, cx: &App) -> Option<RepositoryKey> {
        self.focused_commit_editor_key(window, cx)
            .or_else(|| self.multi_repository.target.clone())
    }

    fn multi_repository_dispatch_context(&self, window: &Window, cx: &Context<Self>) -> KeyContext {
        let mut dispatch_context = KeyContext::new_with_defaults(cx.platform_info().os);
        dispatch_context.add("GitPanel");
        if self.focused_commit_editor_key(window, cx).is_some() {
            dispatch_context.add("CommitEditor");
        } else if self.focus_handle.contains_focused(window, cx) {
            dispatch_context.add("menu");
            dispatch_context.add("ChangesList");
        }
        dispatch_context
    }

    fn toggle_repository_section_collapsed(
        &mut self,
        key: &RepositoryKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let collapsed = self
            .multi_repository
            .section_states
            .get(key)
            .is_some_and(|state| state.collapsed);
        self.set_repository_section_collapsed(key, !collapsed, window, cx);
    }

    fn set_repository_section_collapsed(
        &mut self,
        key: &RepositoryKey,
        collapsed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.multi_repository.section_states.get_mut(key) else {
            return;
        };
        if state.collapsed == collapsed {
            return;
        }
        state.collapsed = collapsed;
        if !collapsed {
            self.ensure_section_commit_editor(key, window, cx);
        }
        self.sync_multi_repository_rows(cx);
        self.serialize_multi_repository(cx);
    }

    fn set_section_group_collapsed(
        &mut self,
        key: &RepositoryKey,
        group: ChangeGroup,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.multi_repository.section_states.get_mut(key) else {
            return;
        };
        let changed = if collapsed {
            state.collapsed_groups.insert(group)
        } else {
            state.collapsed_groups.remove(&group)
        };
        if changed {
            self.sync_multi_repository_rows(cx);
            self.serialize_multi_repository(cx);
        }
    }

    fn toggle_section_group_collapsed(
        &mut self,
        key: &RepositoryKey,
        group: ChangeGroup,
        cx: &mut Context<Self>,
    ) {
        let collapsed = self
            .multi_repository
            .section_states
            .get(key)
            .is_some_and(|state| state.collapsed_groups.contains(&group));
        self.set_section_group_collapsed(key, group, !collapsed, cx);
    }

    /// Expands a repository's section and scrolls to it without hiding the
    /// other repositories.
    fn reveal_repository_section(
        &mut self,
        key: &RepositoryKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_repository_section_collapsed(key, false, window, cx);
        let header = RowKey {
            repository: key.clone(),
            kind: RowKeyKind::Header,
        };
        if let Some(item_ix) = self.multi_repository.row_index(&header) {
            self.multi_repository.list_state.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
        }
        self.multi_repository.selected = Some(header);
        self.set_multi_repository_target(key, cx);
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn select_multi_repository_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(key) = self.multi_repository.row_keys.get(index).cloned() else {
            return;
        };
        self.multi_repository
            .list_state
            .scroll_to_reveal_item(index);
        let repository = key.repository.clone();
        self.multi_repository.selected = Some(key);
        self.set_multi_repository_target(&repository, cx);
        cx.notify();
    }

    fn move_multi_repository_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = {
            let keys = &self.multi_repository.row_keys;
            let is_selectable =
                |index: &usize| keys.get(*index).is_some_and(|key| key.kind.is_selectable());
            match (self.multi_repository.selected_row_index(), forward) {
                (Some(current), true) => (current + 1..keys.len()).find(is_selectable),
                (Some(current), false) => (0..current).rev().find(is_selectable),
                (None, true) => (0..keys.len()).find(is_selectable),
                (None, false) => (0..keys.len()).rev().find(is_selectable),
            }
        };
        if let Some(next) = next {
            self.select_multi_repository_row(next, cx);
        }
    }

    fn select_multi_repository_edge(&mut self, first: bool, cx: &mut Context<Self>) {
        self.multi_repository.selected = None;
        self.move_multi_repository_selection(first, cx);
    }

    fn multi_repository_select_next(
        &mut self,
        _: &menu::SelectNext,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_multi_repository_selection(true, cx);
    }

    fn multi_repository_select_previous(
        &mut self,
        _: &menu::SelectPrevious,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_multi_repository_selection(false, cx);
    }

    fn multi_repository_select_first(
        &mut self,
        _: &menu::SelectFirst,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_multi_repository_edge(true, cx);
    }

    fn multi_repository_select_last(
        &mut self,
        _: &menu::SelectLast,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_multi_repository_edge(false, cx);
    }

    fn multi_repository_next_entry(
        &mut self,
        _: &NextEntry,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_multi_repository_selection(true, cx);
    }

    fn multi_repository_previous_entry(
        &mut self,
        _: &PreviousEntry,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_multi_repository_selection(false, cx);
    }

    fn multi_repository_first_entry(
        &mut self,
        _: &FirstEntry,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_multi_repository_edge(true, cx);
    }

    fn multi_repository_last_entry(
        &mut self,
        _: &LastEntry,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_multi_repository_edge(false, cx);
    }

    fn multi_repository_confirm(
        &mut self,
        _: &menu::Confirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_selected_multi_repository_row(false, window, cx);
    }

    fn multi_repository_secondary_confirm(
        &mut self,
        _: &menu::SecondaryConfirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_selected_multi_repository_row(true, window, cx);
    }

    fn activate_selected_multi_repository_row(
        &mut self,
        secondary: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selected) = self.multi_repository.selected.clone() else {
            return;
        };
        match &selected.kind {
            RowKeyKind::Header => {
                self.toggle_repository_section_collapsed(&selected.repository, window, cx);
            }
            RowKeyKind::Group(group) => {
                self.toggle_section_group_collapsed(&selected.repository, *group, cx);
            }
            RowKeyKind::File(group, path) => {
                if let Some(entry) =
                    self.multi_repository
                        .section_entry(&selected.repository, *group, path)
                {
                    self.open_section_entry(
                        &selected.repository,
                        *group,
                        &entry,
                        secondary,
                        window,
                        cx,
                    );
                }
            }
            RowKeyKind::CommitEditor | RowKeyKind::Notice | RowKeyKind::Clean => {}
        }
    }

    fn set_selected_multi_repository_row_collapsed(
        &mut self,
        collapsed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selected) = self.multi_repository.selected.clone() else {
            return;
        };
        match &selected.kind {
            RowKeyKind::Header => {
                self.set_repository_section_collapsed(&selected.repository, collapsed, window, cx);
            }
            RowKeyKind::Group(group) => {
                self.set_section_group_collapsed(&selected.repository, *group, collapsed, cx);
            }
            RowKeyKind::File(group, _) if collapsed => {
                let group_row = RowKey {
                    repository: selected.repository.clone(),
                    kind: RowKeyKind::Group(*group),
                };
                if let Some(index) = self.multi_repository.row_index(&group_row) {
                    self.select_multi_repository_row(index, cx);
                }
            }
            _ => {}
        }
    }

    fn multi_repository_collapse_selected(
        &mut self,
        _: &CollapseSelectedEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_selected_multi_repository_row_collapsed(true, window, cx);
    }

    fn multi_repository_expand_selected(
        &mut self,
        _: &ExpandSelectedEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_selected_multi_repository_row_collapsed(false, window, cx);
    }

    pub(super) fn multi_repository_focus_editor(
        &mut self,
        _: &FocusEditor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.multi_repository_action_target(window, cx) else {
            return;
        };
        self.set_repository_section_collapsed(&key, false, window, cx);
        let editor = self
            .multi_repository
            .section_states
            .get(&key)
            .and_then(|state| state.commit_editor.clone());
        if let Some(editor) = editor {
            window.focus(&editor.focus_handle(cx), cx);
        }
    }

    fn multi_repository_focus_changes(
        &mut self,
        _: &FocusChanges,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.multi_repository_action_target(window, cx);
        self.focus_handle.focus(window, cx);
        if self.multi_repository.selected.is_none()
            && let Some(target) = target
        {
            self.multi_repository.selected = Some(RowKey {
                repository: target,
                kind: RowKeyKind::Header,
            });
        }
        cx.notify();
    }

    fn multi_repository_cancel(
        &mut self,
        _: &menu::Cancel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focused_commit_editor_key(window, cx).is_some() {
            self.focus_handle.focus(window, cx);
        }
    }

    fn multi_repository_git_cancel(
        &mut self,
        _: &git::Cancel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focused_commit_editor_key(window, cx).is_some() {
            self.focus_handle.focus(window, cx);
        }
    }

    fn multi_repository_commit(&mut self, _: &Commit, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.commit_repository_section(&key, window, cx);
        }
    }

    fn multi_repository_stage_all(
        &mut self,
        _: &StageAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.stage_all_in_repository_section(&key, cx);
        }
    }

    fn multi_repository_unstage_all(
        &mut self,
        _: &UnstageAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.unstage_all_in_repository_section(&key, cx);
        }
    }

    fn multi_repository_toggle_staged(
        &mut self,
        _: &ToggleStaged,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_selected_multi_repository_row_stage(None, cx);
    }

    fn multi_repository_stage_file(
        &mut self,
        _: &git::StageFile,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_selected_multi_repository_row_stage(Some(true), cx);
    }

    fn multi_repository_unstage_file(
        &mut self,
        _: &git::UnstageFile,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_selected_multi_repository_row_stage(Some(false), cx);
    }

    fn change_selected_multi_repository_row_stage(
        &mut self,
        stage: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(selected) = self.multi_repository.selected.clone() else {
            return;
        };
        match &selected.kind {
            RowKeyKind::File(group, path) => {
                let stage = stage.unwrap_or_else(|| group.primary_action_stages());
                self.change_section_paths_stage(
                    &selected.repository,
                    vec![path.clone()],
                    stage,
                    cx,
                );
            }
            // Marking conflicts as resolved in bulk is too easy to do by
            // accident, so that group is only staged file by file.
            RowKeyKind::Group(group) if *group != ChangeGroup::Conflicts => {
                let stage = stage.unwrap_or_else(|| group.primary_action_stages());
                let paths = self
                    .multi_repository
                    .section(&selected.repository)
                    .map(|section| section.paths(*group))
                    .unwrap_or_default();
                self.change_section_paths_stage(&selected.repository, paths, stage, cx);
            }
            _ => {}
        }
    }

    fn multi_repository_fetch(
        &mut self,
        _: &git::Fetch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.fetch_repository_section(&key, window, cx);
        }
    }

    fn multi_repository_fetch_from(
        &mut self,
        _: &git::FetchFrom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.fetch_repository_section(&key, window, cx);
        }
    }

    fn multi_repository_pull(
        &mut self,
        _: &git::Pull,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.pull_repository_section(&key, false, window, cx);
        }
    }

    fn multi_repository_pull_rebase(
        &mut self,
        _: &git::PullRebase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.pull_repository_section(&key, true, window, cx);
        }
    }

    fn multi_repository_push(
        &mut self,
        _: &git::Push,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.push_repository_section(&key, false, false, window, cx);
        }
    }

    fn multi_repository_push_to(
        &mut self,
        _: &git::PushTo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.push_repository_section(&key, false, true, window, cx);
        }
    }

    fn multi_repository_force_push(
        &mut self,
        _: &git::ForcePush,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.multi_repository_action_target(window, cx) {
            self.push_repository_section(&key, true, false, window, cx);
        }
    }

    fn change_section_paths_stage(
        &mut self,
        key: &RepositoryKey,
        paths: Vec<RepoPath>,
        stage: bool,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let Some(repository) = self.section_repository(key) else {
            return;
        };
        let task = repository.update(cx, |repository, cx| {
            if stage {
                repository.stage_entries(paths, cx)
            } else {
                repository.unstage_entries(paths, cx)
            }
        });
        let clears_notice = self
            .multi_repository
            .section_states
            .get(key)
            .is_some_and(|state| state.notice == Some(SectionNotice::NothingStaged));
        if clears_notice {
            self.set_section_notice(key, None, cx);
        }
        cx.spawn({
            let key = key.clone();
            async move |this, cx| {
                if let Err(error) = task.await {
                    this.update(cx, |this, cx| {
                        this.section_operation_failed(
                            &key,
                            if stage { "add" } else { "reset" },
                            error,
                            cx,
                        );
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    pub(super) fn stage_all_in_repository_section(
        &mut self,
        key: &RepositoryKey,
        cx: &mut Context<Self>,
    ) {
        let paths = self
            .multi_repository
            .section(key)
            .map(|section| section.stageable_paths())
            .unwrap_or_default();
        self.change_section_paths_stage(key, paths, true, cx);
    }

    pub(super) fn unstage_all_in_repository_section(
        &mut self,
        key: &RepositoryKey,
        cx: &mut Context<Self>,
    ) {
        let paths = self
            .multi_repository
            .section(key)
            .map(|section| section.paths(ChangeGroup::Staged))
            .unwrap_or_default();
        self.change_section_paths_stage(key, paths, false, cx);
    }

    fn section_commit_message(
        &self,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let message = editor.read(cx).text(cx);
        if message.trim().is_empty() {
            return None;
        }
        let git_commit_language = editor.read(cx).language_at(MultiBufferOffset(0), cx);
        let buffer = cx.new(|cx| {
            let mut buffer = Buffer::local(message, cx);
            buffer.set_language(git_commit_language, cx);
            buffer
        });
        let rewrap_editor = cx.new(|cx| Editor::for_buffer(buffer, None, window, cx));
        let wrapped_message = rewrap_editor.update(cx, |editor, cx| {
            editor.select_all(&Default::default(), window, cx);
            editor.rewrap(
                RewrapOptions {
                    override_language_settings: false,
                    preserve_existing_whitespace: true,
                    line_length: None,
                },
                cx,
            );
            editor.text(cx)
        });
        (!wrapped_message.trim().is_empty()).then_some(wrapped_message)
    }

    /// Commits the staged changes of one repository with the message from
    /// that repository's own commit editor.
    ///
    /// Unlike the single-repository view, nothing is staged implicitly: with
    /// no staged changes the section offers to stage instead.
    pub(super) fn commit_repository_section(
        &mut self,
        key: &RepositoryKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(section) = self.multi_repository.section(key) else {
            return;
        };
        let repository = section.repository.clone();
        let has_staged_changes = section.has_staged_changes();
        let has_unresolved_conflicts = section.has_unresolved_conflicts();
        let Some(state) = self.multi_repository.section_states.get(key) else {
            return;
        };
        if state.pending_commit.is_some() {
            return;
        }
        let Some(editor) = state.commit_editor.clone() else {
            return;
        };

        if has_unresolved_conflicts {
            self.set_section_notice(key, Some(SectionNotice::UnresolvedConflicts), cx);
            return;
        }
        if !has_staged_changes {
            self.set_section_notice(key, Some(SectionNotice::NothingStaged), cx);
            return;
        }
        let Some(message) = self.section_commit_message(&editor, window, cx) else {
            self.set_section_notice(key, Some(SectionNotice::EmptyMessage), cx);
            window.focus(&editor.focus_handle(cx), cx);
            return;
        };

        let draft = editor.read(cx).text(cx);
        let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() else {
            return;
        };
        let display_name = self.section_display_name(key);
        let askpass = self.askpass_delegate(format!("git commit ({display_name})"), window, cx);
        let options = CommitOptions {
            amend: false,
            signoff: self.signoff_enabled,
            allow_empty: false,
            no_verify: false,
        };
        let commit = repository.update(cx, |repository, cx| {
            repository.commit(message.into(), None, options, askpass, cx)
        });

        let task = cx.spawn({
            let key = key.clone();
            async move |this, cx| {
                let result: anyhow::Result<()> = async { commit.await? }.await;
                this.update(cx, |this, cx| {
                    if let Some(state) = this.multi_repository.section_states.get_mut(&key) {
                        state.pending_commit = None;
                    }
                    match result {
                        Ok(()) => {
                            // Text typed while the commit was running is a
                            // new draft and has to survive.
                            if buffer.read(cx).text() == draft {
                                buffer.update(cx, |buffer, cx| buffer.set_text("", cx));
                            }
                            this.set_section_notice(&key, None, cx);
                            this.serialize(cx);
                        }
                        Err(error) => this.section_operation_failed(&key, "commit", error, cx),
                    }
                    cx.notify();
                })
                .ok();
            }
        });
        if let Some(state) = self.multi_repository.section_states.get_mut(key) {
            state.pending_commit = Some(task);
            state.notice = None;
        }
        self.sync_multi_repository_rows(cx);
    }

    fn start_section_remote_operation(
        &mut self,
        key: &RepositoryKey,
        kind: RemoteOperationKind,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.multi_repository.section_states.get_mut(key) else {
            return false;
        };
        if state.pending_remote_operation.is_some() {
            return false;
        }
        state.pending_remote_operation = Some(kind);
        cx.notify();
        true
    }

    fn finish_section_remote_operation(&mut self, key: &RepositoryKey, cx: &mut Context<Self>) {
        if let Some(state) = self.multi_repository.section_states.get_mut(key) {
            state.pending_remote_operation = None;
        }
        cx.notify();
    }

    fn section_remote_operation_finished(
        &mut self,
        key: &RepositoryKey,
        action: RemoteAction,
        result: anyhow::Result<RemoteCommandOutput>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(output) => {
                let clears_notice =
                    self.multi_repository
                        .section_states
                        .get(key)
                        .is_some_and(|state| {
                            state.notice.as_ref().is_some_and(SectionNotice::is_error)
                        });
                if clears_notice {
                    self.set_section_notice(key, None, cx);
                }
                self.show_section_remote_output(key, action, output, cx);
            }
            Err(error) => self.section_operation_failed(key, action.name(), error, cx),
        }
    }

    fn show_section_remote_output(
        &mut self,
        key: &RepositoryKey,
        action: RemoteAction,
        output: RemoteCommandOutput,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let display_name = self.section_display_name(key);

        workspace.update(cx, |workspace, cx| {
            let SuccessMessage { message, style } = remote_output::format_output(&action, output);
            let message = format!("{display_name}: {message}");
            let workspace_weak = cx.weak_entity();
            let operation = action.name();

            let status_toast = StatusToast::new(message, cx, move |this, _cx| {
                use remote_output::SuccessStyle::*;
                let this = this.icon(
                    Icon::new(IconName::GitBranch)
                        .size(IconSize::Small)
                        .color(Color::Muted),
                );
                match style {
                    Toast => this,
                    ToastWithLog { output } => this.action("View Log", move |window, cx| {
                        let output =
                            format!("stdout:\n{}\nstderr:\n{}", output.stdout, output.stderr);
                        workspace_weak
                            .update(cx, move |workspace, cx| {
                                open_output(operation, workspace, &output, window, cx)
                            })
                            .ok();
                    }),
                    // The link printed by the remote belongs to the
                    // repository that was pushed, which is not necessarily
                    // the workspace's active one.
                    CreatePullRequest {
                        label,
                        fallback_url,
                    } => this.action(label, move |_window, cx| cx.open_url(&fallback_url)),
                    OpenPullRequest { label, url } => {
                        this.action(label, move |_window, cx| cx.open_url(&url))
                    }
                }
                .dismiss_button(true)
            });
            workspace.toggle_status_toast(status_toast, cx)
        });
    }

    pub(super) fn fetch_repository_section(
        &mut self,
        key: &RepositoryKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_push_and_pull(cx) {
            return;
        }
        let Some(repository) = self.section_repository(key) else {
            return;
        };
        if !self.start_section_remote_operation(key, RemoteOperationKind::Fetch, cx) {
            return;
        }
        let display_name = self.section_display_name(key);
        let askpass = self.askpass_delegate(format!("git fetch ({display_name})"), window, cx);

        cx.spawn_in(window, {
            let key = key.clone();
            async move |this, cx| {
                let _finish = cx.on_drop(&this, {
                    let key = key.clone();
                    move |this, cx| this.finish_section_remote_operation(&key, cx)
                });
                let fetch = repository.update(cx, |repository, cx| {
                    repository.fetch(FetchOptions::All, Some(askpass), cx)
                });
                let result = fetch.await?;
                this.update(cx, |this, cx| {
                    this.section_remote_operation_finished(
                        &key,
                        RemoteAction::Fetch(None),
                        result,
                        cx,
                    );
                })?;
                anyhow::Ok(())
            }
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn pull_repository_section(
        &mut self,
        key: &RepositoryKey,
        rebase: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_push_and_pull(cx) {
            return;
        }
        let Some(repository) = self.section_repository(key) else {
            return;
        };
        let Some(branch) = repository.read(cx).branch.clone() else {
            self.set_section_notice(
                key,
                Some(SectionNotice::Error(
                    "Cannot pull: no branch is checked out.".into(),
                )),
                cx,
            );
            return;
        };
        if !self.start_section_remote_operation(key, RemoteOperationKind::Pull, cx) {
            return;
        }
        let display_name = self.section_display_name(key);
        let workspace = self.workspace.clone();

        cx.spawn_in(window, {
            let key = key.clone();
            async move |this, cx| {
                let _finish = cx.on_drop(&this, {
                    let key = key.clone();
                    move |this, cx| this.finish_section_remote_operation(&key, cx)
                });
                let remote = pick_section_remote(
                    &repository,
                    workspace,
                    Some(branch.name().to_owned()),
                    false,
                    cx,
                )
                .await;
                let remote = match remote {
                    Ok(Some(remote)) => remote,
                    Ok(None) => return Ok(()),
                    Err(error) => {
                        this.update(cx, |this, cx| {
                            this.section_operation_failed(&key, "pull", error, cx);
                        })?;
                        return Ok(());
                    }
                };
                let askpass = this.update_in(cx, |this, window, cx| {
                    this.askpass_delegate(
                        format!("git pull {} ({display_name})", remote.name),
                        window,
                        cx,
                    )
                })?;
                let branch_name = branch
                    .upstream
                    .is_none()
                    .then(|| branch.name().to_owned().into());
                let pull = repository.update(cx, |repository, cx| {
                    repository.pull(branch_name, remote.name.clone(), rebase, askpass, cx)
                });
                let result = pull.await?;
                this.update(cx, |this, cx| {
                    this.section_remote_operation_finished(
                        &key,
                        RemoteAction::Pull(remote),
                        result,
                        cx,
                    );
                })?;
                anyhow::Ok(())
            }
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn push_repository_section(
        &mut self,
        key: &RepositoryKey,
        force_push: bool,
        select_remote: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_push_and_pull(cx) {
            return;
        }
        let Some(repository) = self.section_repository(key) else {
            return;
        };
        let Some(branch) = repository.read(cx).branch.clone() else {
            self.set_section_notice(
                key,
                Some(SectionNotice::Error(
                    "Cannot push: no branch is checked out.".into(),
                )),
                cx,
            );
            return;
        };
        if !self.start_section_remote_operation(key, RemoteOperationKind::Push, cx) {
            return;
        }
        let options = if force_push {
            Some(PushOptions::Force)
        } else {
            match branch.upstream {
                Some(Upstream {
                    tracking: UpstreamTracking::Gone,
                    ..
                })
                | None => Some(PushOptions::SetUpstream),
                _ => None,
            }
        };
        let display_name = self.section_display_name(key);
        let workspace = self.workspace.clone();

        cx.spawn_in(window, {
            let key = key.clone();
            async move |this, cx| {
                let _finish = cx.on_drop(&this, {
                    let key = key.clone();
                    move |this, cx| this.finish_section_remote_operation(&key, cx)
                });
                let remote = pick_section_remote(
                    &repository,
                    workspace,
                    (!select_remote).then(|| branch.name().to_owned()),
                    true,
                    cx,
                )
                .await;
                let remote = match remote {
                    Ok(Some(remote)) => remote,
                    Ok(None) => return Ok(()),
                    Err(error) => {
                        this.update(cx, |this, cx| {
                            this.section_operation_failed(&key, "push", error, cx);
                        })?;
                        return Ok(());
                    }
                };
                let askpass = this.update_in(cx, |this, window, cx| {
                    this.askpass_delegate(
                        format!("git push {} ({display_name})", remote.name),
                        window,
                        cx,
                    )
                })?;
                let remote_branch_name = branch
                    .upstream
                    .as_ref()
                    .filter(|upstream| matches!(upstream.tracking, UpstreamTracking::Tracked(_)))
                    .and_then(|upstream| upstream.branch_name())
                    .unwrap_or_else(|| branch.name())
                    .to_owned();
                let push = repository.update(cx, |repository, cx| {
                    repository.push(
                        branch.name().to_owned().into(),
                        remote_branch_name.into(),
                        remote.name.clone(),
                        options,
                        askpass,
                        cx,
                    )
                });
                let result = push.await?;
                this.update(cx, |this, cx| {
                    this.section_remote_operation_finished(
                        &key,
                        RemoteAction::Push(branch.name().to_owned().into(), remote),
                        result,
                        cx,
                    );
                })?;
                anyhow::Ok(())
            }
        })
        .detach_and_log_err(cx);
    }

    /// Opens a changed file of one repository, honoring
    /// `git_panel.entry_primary_click_action` like the single-repository view.
    fn open_section_entry(
        &mut self,
        key: &RepositoryKey,
        group: ChangeGroup,
        entry: &GitStatusEntry,
        secondary: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repository) = self.section_repository(key) else {
            return;
        };
        let click_behavior = GitPanelSettings::get_global(cx).entry_primary_click_action;
        let click_behavior = match (click_behavior, secondary) {
            (GitPanelClickBehavior::ProjectDiff, false) => GitPanelClickBehavior::ProjectDiff,
            (GitPanelClickBehavior::ProjectDiff, true) => GitPanelClickBehavior::FileDiff,
            (GitPanelClickBehavior::FileDiff, false) => GitPanelClickBehavior::FileDiff,
            (GitPanelClickBehavior::FileDiff, true) => GitPanelClickBehavior::ProjectDiff,
            (GitPanelClickBehavior::ViewFile, false) => GitPanelClickBehavior::ViewFile,
            (GitPanelClickBehavior::ViewFile, true) => GitPanelClickBehavior::ProjectDiff,
        };

        match click_behavior {
            GitPanelClickBehavior::ProjectDiff => {
                // These diff tabs show the workspace's active repository, so
                // it has to be this one before they are deployed.
                repository.update(cx, |repository, cx| repository.set_as_active_repository(cx));
                let entry = entry.clone();
                self.workspace
                    .update(cx, |workspace, cx| match group {
                        ChangeGroup::Staged => {
                            StagedDiff::deploy_at(workspace, Some(entry), window, cx);
                        }
                        ChangeGroup::Changes => {
                            UnstagedDiff::deploy_at(workspace, Some(entry), window, cx);
                        }
                        ChangeGroup::Conflicts | ChangeGroup::Untracked => {
                            ProjectDiff::deploy_at(workspace, Some(entry), window, cx);
                        }
                    })
                    .ok();
                self.focus_handle.focus(window, cx);
            }
            GitPanelClickBehavior::FileDiff => {
                SoloDiffView::open_or_focus(
                    entry.clone(),
                    repository,
                    group.diff_base(),
                    self.workspace.clone(),
                    window,
                    cx,
                )
                .detach_and_notify_err(self.workspace.clone(), window, cx);
            }
            GitPanelClickBehavior::ViewFile => {
                let Some(project_path) = repository
                    .read(cx)
                    .repo_path_to_project_path(&entry.repo_path, cx)
                else {
                    return;
                };
                self.workspace
                    .update(cx, |workspace, cx| {
                        workspace
                            .open_path_preview(project_path, None, false, false, true, window, cx)
                            .detach_and_notify_err(self.workspace.clone(), window, cx);
                    })
                    .log_err();
            }
        }
    }

    pub(super) fn render_multi_repository_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.shows_multi_repository_view(cx) {
            return None;
        }
        let has_write_access = self.has_write_access(cx);
        let can_push_and_pull = self.can_push_and_pull(cx);

        Some(
            v_flex()
                .id("git_panel")
                .key_context(self.multi_repository_dispatch_context(window, cx))
                .track_focus(&self.focus_handle)
                .when(has_write_access, |this| {
                    this.on_action(cx.listener(Self::multi_repository_commit))
                        .on_action(cx.listener(Self::multi_repository_stage_all))
                        .on_action(cx.listener(Self::multi_repository_unstage_all))
                        .on_action(cx.listener(Self::multi_repository_toggle_staged))
                        .on_action(cx.listener(Self::multi_repository_stage_file))
                        .on_action(cx.listener(Self::multi_repository_unstage_file))
                })
                .when(can_push_and_pull, |this| {
                    this.on_action(cx.listener(Self::multi_repository_fetch))
                        .on_action(cx.listener(Self::multi_repository_fetch_from))
                        .on_action(cx.listener(Self::multi_repository_pull))
                        .on_action(cx.listener(Self::multi_repository_pull_rebase))
                        .on_action(cx.listener(Self::multi_repository_push))
                        .on_action(cx.listener(Self::multi_repository_push_to))
                        .on_action(cx.listener(Self::multi_repository_force_push))
                })
                .on_action(cx.listener(Self::multi_repository_select_next))
                .on_action(cx.listener(Self::multi_repository_select_previous))
                .on_action(cx.listener(Self::multi_repository_select_first))
                .on_action(cx.listener(Self::multi_repository_select_last))
                .on_action(cx.listener(Self::multi_repository_next_entry))
                .on_action(cx.listener(Self::multi_repository_previous_entry))
                .on_action(cx.listener(Self::multi_repository_first_entry))
                .on_action(cx.listener(Self::multi_repository_last_entry))
                .on_action(cx.listener(Self::multi_repository_confirm))
                .on_action(cx.listener(Self::multi_repository_secondary_confirm))
                .on_action(cx.listener(Self::multi_repository_collapse_selected))
                .on_action(cx.listener(Self::multi_repository_expand_selected))
                .on_action(cx.listener(Self::multi_repository_focus_editor))
                .on_action(cx.listener(Self::multi_repository_focus_changes))
                .on_action(cx.listener(Self::multi_repository_cancel))
                .on_action(cx.listener(Self::multi_repository_git_cancel))
                .on_action(cx.listener(Self::close_panel))
                .on_action(cx.listener(Self::activate_changes_tab))
                .on_action(cx.listener(Self::activate_history_tab))
                .size_full()
                .overflow_hidden()
                .bg(cx.theme().colors().panel_background)
                .child(self.render_tab_bar(cx))
                .child(self.render_multi_repository_overview(cx))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(
                            list(
                                self.multi_repository.list_state.clone(),
                                cx.processor(Self::render_multi_repository_row),
                            )
                            .size_full(),
                        )
                        .vertical_scrollbar_for(&self.multi_repository.list_state, window, cx),
                )
                .into_any_element(),
        )
    }

    fn render_section_tracking(&self, branch: Option<&Branch>) -> Option<AnyElement> {
        let branch = branch?;
        let count = |icon: IconName, count: u32| {
            h_flex()
                .gap_0p5()
                .child(Icon::new(icon).size(IconSize::XSmall).color(Color::Muted))
                .child(
                    Label::new(count.to_string())
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
        };
        let element = match branch.upstream.as_ref().map(|upstream| upstream.tracking) {
            Some(UpstreamTracking::Tracked(UpstreamTrackingStatus { ahead, behind })) => {
                if ahead == 0 && behind == 0 {
                    return None;
                }
                h_flex()
                    .flex_none()
                    .gap_1()
                    .when(behind > 0, |this| {
                        this.child(count(IconName::ArrowDown, behind))
                    })
                    .when(ahead > 0, |this| {
                        this.child(count(IconName::ArrowUp, ahead))
                    })
                    .into_any_element()
            }
            Some(UpstreamTracking::Gone) => Label::new("upstream gone")
                .size(LabelSize::Small)
                .color(Color::Warning)
                .into_any_element(),
            None => Label::new("no upstream")
                .size(LabelSize::Small)
                .color(Color::Muted)
                .into_any_element(),
        };
        Some(element)
    }

    fn render_multi_repository_overview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let repository_count = self.multi_repository.sections.len();
        let rows = self
            .multi_repository
            .sections
            .iter()
            .enumerate()
            .map(|(index, section)| {
                let key = section.key.clone();
                let is_target = self.multi_repository.target.as_ref() == Some(&key);
                let repository = section.repository.read(cx);
                let branch = repository.branch.clone();
                let branch_name = branch_label(branch.as_ref(), repository.head_commit.as_ref());
                let work_directory = SharedString::from(repository_key_string(&key));

                h_flex()
                    .id(("multi-repository-overview-row", index))
                    .w_full()
                    .h(rems(1.5))
                    .px_2()
                    .gap_1p5()
                    .cursor_pointer()
                    .when(is_target, |this| {
                        this.bg(cx.theme().colors().ghost_element_selected)
                    })
                    .hover(|style| style.bg(cx.theme().colors().ghost_element_hover))
                    .child(
                        Label::new(section.display_name.clone())
                            .size(LabelSize::Small)
                            .truncate(),
                    )
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_1()
                            .gap_0p5()
                            .child(
                                Icon::new(IconName::GitBranch)
                                    .size(IconSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(
                                Label::new(branch_name)
                                    .size(LabelSize::Small)
                                    .color(Color::Muted)
                                    .truncate(),
                            ),
                    )
                    .children(self.render_section_tracking(branch.as_ref()))
                    .when(section.change_count > 0, |this| {
                        this.child(
                            Chip::new(section.change_count.to_string()).label_color(Color::Muted),
                        )
                    })
                    .tooltip(Tooltip::text(work_directory))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.reveal_repository_section(&key, window, cx);
                    }))
            })
            .collect::<Vec<_>>();

        v_flex()
            .w_full()
            .flex_none()
            .border_b_1()
            .border_color(cx.theme().colors().border)
            .child(
                h_flex()
                    .w_full()
                    .h(rems(1.75))
                    .pl_2()
                    .pr_1()
                    .justify_between()
                    .child(
                        Label::new(format!("Repositories ({repository_count})"))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        IconButton::new("multi-repository-toggle-view", IconName::ListCollapse)
                            .icon_size(IconSize::Small)
                            .icon_color(Color::Muted)
                            .tooltip(Tooltip::for_action_title(
                                "Switch to Single-Repository View",
                                &ToggleMultiRepositoryView,
                            ))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(ToggleMultiRepositoryView.boxed_clone(), cx);
                            }),
                    ),
            )
            .child(
                v_flex()
                    .id("multi-repository-overview")
                    .w_full()
                    .max_h(rems(7.5))
                    .overflow_y_scroll()
                    .pb_1()
                    .children(rows),
            )
    }

    fn render_multi_repository_row(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.multi_repository.rows.get(ix).cloned() else {
            return Empty.into_any_element();
        };
        let Some(section) = self.multi_repository.sections.get(row.section) else {
            return Empty.into_any_element();
        };
        match row.kind {
            RowKind::Header => self.render_repository_header(ix, section, window, cx),
            RowKind::CommitEditor => self.render_section_commit_editor(ix, section, window, cx),
            RowKind::Notice => self.render_section_notice(ix, section, cx),
            RowKind::Clean => h_flex()
                .w_full()
                .h(self.list_item_height())
                .pl_4()
                .child(
                    Label::new("No changes")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .into_any_element(),
            RowKind::Group(group) => self.render_section_group_header(ix, section, group, cx),
            RowKind::File(group, entry) => {
                self.render_section_file(ix, section, group, &entry, window, cx)
            }
        }
    }

    fn multi_repository_row_background(&self, selected: bool, cx: &App) -> gpui::Hsla {
        if selected {
            cx.theme().status().info.alpha(0.08)
        } else {
            cx.theme().colors().ghost_element_background
        }
    }

    fn render_repository_header(
        &self,
        ix: usize,
        section: &RepositorySection,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = section.key.clone();
        let state = self.multi_repository.section_states.get(&key);
        let collapsed = state.is_some_and(|state| state.collapsed);
        let pending_remote_operation = state.and_then(|state| state.pending_remote_operation);
        let is_target = self.multi_repository.target.as_ref() == Some(&key);
        let selected = self.multi_repository.is_selected(&key, &RowKeyKind::Header);
        let focused = selected && self.focus_handle.is_focused(window);
        let can_push_and_pull = self.can_push_and_pull(cx);

        let repository = section.repository.read(cx);
        let branch = repository.branch.clone();
        let branch_name = branch_label(branch.as_ref(), repository.head_commit.as_ref());
        let work_directory = SharedString::from(repository_key_string(&key));
        let display_name = section.display_name.clone();

        let branch_picker = PopoverMenu::new(("multi-repository-branch", ix))
            .menu({
                let workspace = self.workspace.clone();
                let repository = section.repository.clone();
                move |window, cx| {
                    Some(branch_picker::popover(
                        workspace.clone(),
                        false,
                        Some(repository.clone()),
                        window,
                        cx,
                    ))
                }
            })
            .trigger_with_tooltip(
                Button::new(("multi-repository-branch-button", ix), branch_name)
                    .size(ButtonSize::None)
                    .label_size(LabelSize::Small)
                    .color(Color::Muted)
                    .start_icon(
                        Icon::new(IconName::GitBranch)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .truncate(true),
                Tooltip::text(format!("Switch Branch of {display_name}")),
            )
            .anchor(Anchor::TopLeft);

        let remote_button =
            |id: &'static str, icon: IconName, tooltip: String, kind: RemoteOperationKind| {
                let running = matches!(
                    (pending_remote_operation, kind),
                    (Some(RemoteOperationKind::Fetch), RemoteOperationKind::Fetch)
                        | (Some(RemoteOperationKind::Pull), RemoteOperationKind::Pull)
                        | (Some(RemoteOperationKind::Push), RemoteOperationKind::Push)
                );
                let key = key.clone();
                if running {
                    return h_flex()
                        .size(IconSize::Small.rems() + rems(0.375))
                        .justify_center()
                        .child(
                            Icon::new(IconName::LoadCircle)
                                .size(IconSize::Small)
                                .color(Color::Muted)
                                .with_rotate_animation(2),
                        )
                        .into_any_element();
                }
                IconButton::new((id, ix), icon)
                    .icon_size(IconSize::Small)
                    .icon_color(Color::Muted)
                    .disabled(pending_remote_operation.is_some())
                    .tooltip(Tooltip::text(tooltip))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_multi_repository_target(&key, cx);
                        match kind {
                            RemoteOperationKind::Fetch => {
                                this.fetch_repository_section(&key, window, cx);
                            }
                            RemoteOperationKind::Pull => {
                                this.pull_repository_section(&key, false, window, cx);
                            }
                            RemoteOperationKind::Push => {
                                this.push_repository_section(&key, false, false, window, cx);
                            }
                        }
                    }))
                    .into_any_element()
            };

        let push_tooltip = match branch.as_ref().map(|branch| branch.upstream.is_some()) {
            Some(false) => format!("Publish Branch of {display_name}"),
            _ => format!("Push {display_name}"),
        };

        h_flex()
            .id(("multi-repository-header", ix))
            .w_full()
            .h(rems(2.))
            .pr_1()
            .gap_1()
            .cursor_pointer()
            .border_t_1()
            .border_color(if focused {
                cx.theme().colors().panel_focused_border
            } else {
                cx.theme().colors().border_variant
            })
            .bg(if selected {
                self.multi_repository_row_background(true, cx)
            } else {
                cx.theme().colors().elevated_surface_background
            })
            .hover(|style| style.bg(cx.theme().colors().ghost_element_hover))
            // Marks the repository that keyboard actions apply to.
            .child(div().flex_none().h_full().w(px(3.)).bg(if is_target {
                cx.theme().colors().text_accent
            } else {
                gpui::transparent_black()
            }))
            .child(
                Disclosure::new(("multi-repository-disclosure", ix), !collapsed).on_click(
                    cx.listener({
                        let key = key.clone();
                        move |this, _, window, cx| {
                            this.toggle_repository_section_collapsed(&key, window, cx);
                        }
                    }),
                ),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .gap_1p5()
                    .child(
                        div()
                            .id(("multi-repository-name", ix))
                            .min_w_0()
                            .child(
                                Label::new(display_name.clone())
                                    .weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .tooltip(Tooltip::text(work_directory)),
                    )
                    .child(div().min_w_0().child(branch_picker))
                    .children(self.render_section_tracking(branch.as_ref())),
            )
            .when(section.change_count > 0, |this| {
                this.child(Chip::new(section.change_count.to_string()).label_color(Color::Muted))
            })
            .when(can_push_and_pull, |this| {
                this.child(
                    h_flex()
                        .flex_none()
                        .child(remote_button(
                            "multi-repository-fetch",
                            IconName::ArrowCircle,
                            format!("Fetch {display_name}"),
                            RemoteOperationKind::Fetch,
                        ))
                        .child(remote_button(
                            "multi-repository-pull",
                            IconName::ArrowDown,
                            format!("Pull {display_name}"),
                            RemoteOperationKind::Pull,
                        ))
                        .child(remote_button(
                            "multi-repository-push",
                            IconName::ArrowUp,
                            push_tooltip,
                            RemoteOperationKind::Push,
                        )),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.multi_repository.selected = Some(RowKey {
                    repository: key.clone(),
                    kind: RowKeyKind::Header,
                });
                this.set_multi_repository_target(&key, cx);
                this.toggle_repository_section_collapsed(&key, window, cx);
                this.focus_handle.focus(window, cx);
            }))
            .into_any_element()
    }

    fn render_section_commit_editor(
        &self,
        ix: usize,
        section: &RepositorySection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = section.key.clone();
        let state = self.multi_repository.section_states.get(&key);
        let Some(editor) = state.and_then(|state| state.commit_editor.clone()) else {
            return h_flex()
                .w_full()
                .h(self.list_item_height())
                .pl_4()
                .child(
                    Label::new("Loading commit editor…")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .into_any_element();
        };
        let committing = state.is_some_and(|state| state.pending_commit.is_some());
        let has_write_access = self.has_write_access(cx);
        let has_staged_changes = section.has_staged_changes();
        let can_stage = !section.stageable_paths().is_empty();
        let has_message = !editor.read(cx).text(cx).trim().is_empty();
        let can_commit = has_write_access
            && has_staged_changes
            && has_message
            && !committing
            && !section.has_unresolved_conflicts();
        let editor_focus_handle = editor.focus_handle(cx);
        let editor_focused = editor_focus_handle.is_focused(window);
        let editor_style = git_commit_editor_style(
            ThemeSettings::get_global(cx).git_commit_buffer_font_size(cx),
            cx,
        );
        let display_name = section.display_name.clone();

        let commit_tooltip = if committing {
            "Commit in progress".to_string()
        } else if section.has_unresolved_conflicts() {
            "Resolve and stage the conflicts first".to_string()
        } else if !has_staged_changes {
            format!("No staged changes in {display_name}")
        } else if !has_message {
            "Enter a commit message".to_string()
        } else {
            format!("Commit staged changes of {display_name}")
        };

        v_flex()
            .w_full()
            .px_2()
            .pt_1()
            .pb_1p5()
            .gap_1()
            .child(
                div()
                    .id(("multi-repository-commit-editor", ix))
                    .w_full()
                    .px_1p5()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(if editor_focused {
                        cx.theme().colors().border_focused
                    } else {
                        cx.theme().colors().border
                    })
                    .bg(cx.theme().colors().editor_background)
                    .cursor_text()
                    .on_click({
                        let editor_focus_handle = editor_focus_handle.clone();
                        move |_, window, cx| window.focus(&editor_focus_handle, cx)
                    })
                    .on_action(|&zed_actions::editor::MoveUp, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_action(|&zed_actions::editor::MoveDown, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(EditorElement::new(&editor, editor_style)),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new(("multi-repository-stage-all", ix), "Stage All")
                                    .label_size(LabelSize::Small)
                                    .size(ButtonSize::Compact)
                                    .disabled(!has_write_access || !can_stage)
                                    .tooltip(Tooltip::text(format!(
                                        "Stage all changes in {display_name}"
                                    )))
                                    .on_click(cx.listener({
                                        let key = key.clone();
                                        move |this, _, _, cx| {
                                            this.set_multi_repository_target(&key, cx);
                                            this.stage_all_in_repository_section(&key, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new(("multi-repository-unstage-all", ix), "Unstage All")
                                    .label_size(LabelSize::Small)
                                    .size(ButtonSize::Compact)
                                    .disabled(!has_write_access || !has_staged_changes)
                                    .tooltip(Tooltip::text(format!(
                                        "Unstage all changes in {display_name}"
                                    )))
                                    .on_click(cx.listener({
                                        let key = key.clone();
                                        move |this, _, _, cx| {
                                            this.set_multi_repository_target(&key, cx);
                                            this.unstage_all_in_repository_section(&key, cx);
                                        }
                                    })),
                            ),
                    )
                    .child(
                        Button::new(
                            ("multi-repository-commit", ix),
                            if committing {
                                "Committing…"
                            } else {
                                "Commit"
                            },
                        )
                        .label_size(LabelSize::Small)
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Filled)
                        .layer(ElevationIndex::ModalSurface)
                        .disabled(!can_commit)
                        .tooltip(move |_window, cx| {
                            if can_commit {
                                Tooltip::for_action_in(
                                    commit_tooltip.clone(),
                                    &git::Commit,
                                    &editor_focus_handle,
                                    cx,
                                )
                            } else {
                                Tooltip::simple(commit_tooltip.clone(), cx)
                            }
                        })
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.set_multi_repository_target(&key, cx);
                                this.commit_repository_section(&key, window, cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    fn render_section_notice(
        &self,
        ix: usize,
        section: &RepositorySection,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = section.key.clone();
        let Some(notice) = self
            .multi_repository
            .section_states
            .get(&key)
            .and_then(|state| state.notice.clone())
        else {
            return Empty.into_any_element();
        };
        let (icon, color) = if notice.is_error() {
            (IconName::XCircle, Color::Error)
        } else {
            (IconName::Warning, Color::Warning)
        };
        let offers_staging =
            notice == SectionNotice::NothingStaged && !section.stageable_paths().is_empty();

        h_flex()
            .w_full()
            .px_2()
            .pb_1p5()
            .gap_1p5()
            .items_start()
            .child(Icon::new(icon).size(IconSize::Small).color(color))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Label::new(notice.message()).size(LabelSize::Small)),
            )
            .when(offers_staging, |this| {
                this.child(
                    Button::new(("multi-repository-notice-stage-all", ix), "Stage All")
                        .label_size(LabelSize::Small)
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Filled)
                        .on_click(cx.listener({
                            let key = key.clone();
                            move |this, _, _, cx| this.stage_all_in_repository_section(&key, cx)
                        })),
                )
            })
            .child(
                IconButton::new(("multi-repository-notice-dismiss", ix), IconName::Close)
                    .icon_size(IconSize::XSmall)
                    .icon_color(Color::Muted)
                    .tooltip(Tooltip::text("Dismiss"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_section_notice(&key, None, cx);
                    })),
            )
            .into_any_element()
    }

    fn render_section_group_header(
        &self,
        ix: usize,
        section: &RepositorySection,
        group: ChangeGroup,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = section.key.clone();
        let collapsed = self
            .multi_repository
            .section_states
            .get(&key)
            .is_some_and(|state| state.collapsed_groups.contains(&group));
        let selected = self
            .multi_repository
            .is_selected(&key, &RowKeyKind::Group(group));
        let count = section.entries(group).len();
        let has_write_access = self.has_write_access(cx);
        let stages = group.primary_action_stages();

        h_flex()
            .id(("multi-repository-group", ix))
            .w_full()
            .h(self.list_item_height())
            .pl_3()
            .pr_1()
            .gap_1()
            .cursor_pointer()
            .bg(self.multi_repository_row_background(selected, cx))
            .hover(|style| style.bg(cx.theme().colors().ghost_element_hover))
            .child(
                Icon::new(if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                })
                .size(IconSize::XSmall)
                .color(Color::Muted),
            )
            .when(group == ChangeGroup::Conflicts, |this| {
                this.child(
                    Icon::new(IconName::Warning)
                        .size(IconSize::XSmall)
                        .color(Color::Warning),
                )
            })
            .child(Label::new(group.title()).size(LabelSize::Small).color(
                if group == ChangeGroup::Conflicts {
                    Color::VersionControlConflict
                } else {
                    Color::Muted
                },
            ))
            .child(Chip::new(count.to_string()).label_color(Color::Muted))
            .child(div().flex_1())
            .when(
                has_write_access && group != ChangeGroup::Conflicts,
                |this| {
                    this.child(
                        IconButton::new(
                            ("multi-repository-group-stage", ix),
                            if stages {
                                IconName::Plus
                            } else {
                                IconName::Dash
                            },
                        )
                        .icon_size(IconSize::Small)
                        .icon_color(Color::Muted)
                        .tooltip(Tooltip::text(if stages {
                            format!("Stage All {}", group.title())
                        } else {
                            "Unstage All".to_string()
                        }))
                        .on_click(cx.listener({
                            let key = key.clone();
                            move |this, _, _, cx| {
                                let paths = this
                                    .multi_repository
                                    .section(&key)
                                    .map(|section| section.paths(group))
                                    .unwrap_or_default();
                                this.set_multi_repository_target(&key, cx);
                                this.change_section_paths_stage(&key, paths, stages, cx);
                            }
                        })),
                    )
                },
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.multi_repository.selected = Some(RowKey {
                    repository: key.clone(),
                    kind: RowKeyKind::Group(group),
                });
                this.set_multi_repository_target(&key, cx);
                this.toggle_section_group_collapsed(&key, group, cx);
                this.focus_handle.focus(window, cx);
            }))
            .into_any_element()
    }

    fn render_section_file(
        &self,
        ix: usize,
        section: &RepositorySection,
        group: ChangeGroup,
        entry: &GitStatusEntry,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = section.key.clone();
        let settings = GitPanelSettings::get_global(cx);
        let path_style = self.project.read(cx).path_style(cx);
        let git_path_style = ProjectSettings::get_global(cx).git.path_style;
        let status = entry.status;
        let row_kind = RowKeyKind::File(group, entry.repo_path.clone());
        let selected = self.multi_repository.is_selected(&key, &row_kind);
        let focused = selected && self.focus_handle.is_focused(window);
        let has_write_access = self.has_write_access(cx);
        let stages = group.primary_action_stages();
        let is_conflict = group == ChangeGroup::Conflicts;

        let label_color = if settings.status_style == StatusStyle::LabelColor {
            if is_conflict {
                Color::VersionControlConflict
            } else if status.is_created() {
                Color::VersionControlAdded
            } else if status.is_modified() {
                Color::VersionControlModified
            } else if status.is_deleted() {
                Color::Disabled
            } else {
                Color::VersionControlAdded
            }
        } else if is_conflict {
            Color::VersionControlConflict
        } else {
            Color::Default
        };
        let path_color = if status.is_deleted() {
            Color::Disabled
        } else {
            Color::Muted
        };
        let file_icon = settings
            .file_icons
            .then(|| FileIcons::get_icon(entry.repo_path.as_std_path(), cx))
            .flatten();
        let stage_tooltip = if is_conflict {
            "Mark as Resolved"
        } else if stages {
            "Stage"
        } else {
            "Unstage"
        };

        h_flex()
            .id(("multi-repository-file", ix))
            .w_full()
            .h(self.list_item_height())
            .pl_6()
            .pr_1()
            .gap_1p5()
            .cursor_pointer()
            .border_1()
            .border_color(if focused {
                cx.theme().colors().panel_focused_border
            } else {
                gpui::transparent_black()
            })
            .bg(self.multi_repository_row_background(selected, cx))
            .hover(|style| style.bg(cx.theme().colors().ghost_element_hover))
            .when(settings.file_icons, |this| {
                this.child(
                    file_icon
                        .map(Icon::from_path)
                        .unwrap_or_else(|| Icon::new(IconName::File))
                        .size(IconSize::Small)
                        .color(Color::Muted),
                )
            })
            .when(settings.status_style != StatusStyle::LabelColor, |this| {
                this.child(git_status_icon(status))
            })
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .child(self.path_formatted(
                        entry.parent_dir(path_style),
                        path_color,
                        entry.display_name(path_style),
                        label_color,
                        path_style,
                        git_path_style,
                        status.is_deleted(),
                    )),
            )
            .when(is_conflict, |this| {
                this.child(
                    h_flex()
                        .flex_none()
                        .gap_0p5()
                        .child(
                            Icon::new(IconName::Warning)
                                .size(IconSize::XSmall)
                                .color(Color::Warning),
                        )
                        .child(
                            Label::new("Conflict")
                                .size(LabelSize::Small)
                                .color(Color::VersionControlConflict),
                        ),
                )
            })
            .when(settings.diff_stats, |this| {
                this.when_some(entry.diff_stat, |this, stat| {
                    this.child(ui::DiffStat::new(
                        ("multi-repository-diff-stat", ix),
                        stat.added as usize,
                        stat.deleted as usize,
                    ))
                })
            })
            .when(has_write_access, |this| {
                this.child(
                    IconButton::new(
                        ("multi-repository-file-stage", ix),
                        if stages {
                            IconName::Plus
                        } else {
                            IconName::Dash
                        },
                    )
                    .icon_size(IconSize::Small)
                    .icon_color(Color::Muted)
                    .tooltip(Tooltip::text(stage_tooltip))
                    .on_click(cx.listener({
                        let key = key.clone();
                        let path = entry.repo_path.clone();
                        move |this, _, _, cx| {
                            this.set_multi_repository_target(&key, cx);
                            this.change_section_paths_stage(&key, vec![path.clone()], stages, cx);
                        }
                    })),
                )
            })
            .on_click(cx.listener({
                let entry = entry.clone();
                move |this, event: &ClickEvent, window, cx| {
                    this.multi_repository.selected = Some(RowKey {
                        repository: key.clone(),
                        kind: RowKeyKind::File(group, entry.repo_path.clone()),
                    });
                    this.set_multi_repository_target(&key, cx);
                    let secondary = event.modifiers().secondary(cx);
                    this.open_section_entry(&key, group, &entry, secondary, window, cx);
                    cx.notify();
                }
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
