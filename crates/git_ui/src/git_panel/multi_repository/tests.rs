use super::*;
use git::{
    repository::repo_path,
    status::{UnmergedStatus, UnmergedStatusCode},
};
use gpui::{TestAppContext, UpdateGlobal as _, VisualTestContext, point, size};
use project::FakeFs;
use serde_json::json;
use theme::LoadThemes;
use util::path;
use workspace::MultiWorkspace;

const ALPHA: &str = path!("/root/alpha");
const ALPHA_GIT: &str = path!("/root/alpha/.git");
const BETA: &str = path!("/root/beta");
const BETA_GIT: &str = path!("/root/beta/.git");

fn init_test(cx: &mut TestAppContext) {
    zlog::init_test();

    cx.update(|cx| {
        let settings_store = SettingsStore::test(cx);
        cx.set_global(settings_store);
        theme_settings::init(LoadThemes::JustBase, cx);
        language_model::init(cx);
        editor::init(cx);
        crate::init(cx);
    });
}

fn repository_key(path: &str) -> RepositoryKey {
    Arc::from(Path::new(path))
}

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    cx.run_until_parked();
}

/// Two repositories that both have a modified `src/main.rs`; `alpha` also has
/// an untracked file.
async fn two_repositories(cx: &mut TestAppContext) -> Arc<FakeFs> {
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "alpha": {
                ".git": {},
                "src": { "main.rs": "fn alpha() { changed }\n" },
                "new.txt": "new in alpha\n",
            },
            "beta": {
                ".git": {},
                "src": { "main.rs": "fn beta() { changed }\n" },
            },
        }),
    )
    .await;
    fs.set_head_and_index_for_repo(
        Path::new(ALPHA_GIT),
        &[("src/main.rs", "fn alpha() {}\n".to_string())],
    );
    fs.set_head_and_index_for_repo(
        Path::new(BETA_GIT),
        &[("src/main.rs", "fn beta() {}\n".to_string())],
    );
    fs
}

async fn open_panel(
    fs: Arc<FakeFs>,
    roots: &[&str],
    serialized_panel: Option<SerializedGitPanel>,
    cx: &mut TestAppContext,
) -> (
    Entity<Project>,
    Entity<Workspace>,
    Entity<GitPanel>,
    VisualTestContext,
) {
    let roots = roots.iter().map(Path::new).collect::<Vec<_>>();
    let project = Project::test(fs, roots, cx).await;
    open_panel_for_project(project, serialized_panel, cx)
}

fn open_panel_for_project(
    project: Entity<Project>,
    serialized_panel: Option<SerializedGitPanel>,
    cx: &mut TestAppContext,
) -> (
    Entity<Project>,
    Entity<Workspace>,
    Entity<GitPanel>,
    VisualTestContext,
) {
    project.read_with(cx, |project, _| {
        project.languages().add(Arc::new(language::Language::new(
            language::LanguageConfig {
                name: "Git Commit".into(),
                ..Default::default()
            },
            None,
        )));
    });
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    cx.run_until_parked();

    let panel = workspace.update_in(&mut cx, |workspace, window, cx| {
        GitPanel::new_with_serialized_panel(workspace, serialized_panel, window, cx)
    });
    settle(&mut cx);
    (project, workspace, panel, cx)
}

fn section_names(panel: &Entity<GitPanel>, cx: &mut VisualTestContext) -> Vec<String> {
    panel.read_with(cx, |panel, _| {
        panel
            .multi_repository
            .sections
            .iter()
            .map(|section| section.display_name.to_string())
            .collect()
    })
}

fn group_paths(
    panel: &Entity<GitPanel>,
    key: &RepositoryKey,
    group: ChangeGroup,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    panel.read_with(cx, |panel, _| {
        panel
            .multi_repository
            .section(key)
            .expect("repository should have a section")
            .entries(group)
            .iter()
            .map(|entry| entry.repo_path.as_unix_str().to_string())
            .collect()
    })
}

fn commit_buffer(
    panel: &Entity<GitPanel>,
    key: &RepositoryKey,
    cx: &mut VisualTestContext,
) -> Entity<Buffer> {
    panel.read_with(cx, |panel, cx| {
        let editor = panel
            .multi_repository
            .section_states
            .get(key)
            .and_then(|state| state.commit_editor.clone())
            .expect("section should have a commit editor");
        editor
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .expect("commit editor should show a single buffer")
    })
}

fn draft(panel: &Entity<GitPanel>, key: &RepositoryKey, cx: &mut VisualTestContext) -> String {
    commit_buffer(panel, key, cx).read_with(cx, |buffer, _| buffer.text())
}

fn set_draft(
    panel: &Entity<GitPanel>,
    key: &RepositoryKey,
    text: &str,
    cx: &mut VisualTestContext,
) {
    commit_buffer(panel, key, cx).update(cx, |buffer, cx| buffer.set_text(text, cx));
}

fn notice(
    panel: &Entity<GitPanel>,
    key: &RepositoryKey,
    cx: &mut VisualTestContext,
) -> Option<SectionNotice> {
    panel.read_with(cx, |panel, _| {
        panel
            .multi_repository
            .section_states
            .get(key)
            .and_then(|state| state.notice.clone())
    })
}

fn repository(
    panel: &Entity<GitPanel>,
    key: &RepositoryKey,
    cx: &mut VisualTestContext,
) -> Entity<Repository> {
    panel.read_with(cx, |panel, _| {
        panel
            .section_repository(key)
            .expect("repository should have a section")
    })
}

fn index_text(fs: &FakeFs, dot_git: &str, path: &str) -> Option<String> {
    fs.with_git_state(Path::new(dot_git), false, |state| {
        state
            .index_contents
            .get(&repo_path(path))
            .map(|content| String::from_utf8_lossy(content).into_owned())
    })
    .expect("fake repository should exist")
}

fn commit_count(fs: &FakeFs, dot_git: &str) -> usize {
    fs.with_git_state(Path::new(dot_git), false, |state| {
        state.commit_history.len()
    })
    .expect("fake repository should exist")
}

#[gpui::test]
async fn test_every_repository_has_a_section_with_its_own_commit_editor(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (_project, _workspace, panel, mut cx) = open_panel(fs, &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));

    assert_eq!(section_names(&panel, &mut cx), ["alpha", "beta"]);
    panel.read_with(&cx, |panel, cx| {
        assert!(panel.shows_multi_repository_view(cx));
        assert_eq!(panel.multi_repository_changes_count(cx), Some(3));
    });
    assert_eq!(
        group_paths(&panel, &alpha, ChangeGroup::Changes, &mut cx),
        ["src/main.rs"]
    );
    assert_eq!(
        group_paths(&panel, &alpha, ChangeGroup::Untracked, &mut cx),
        ["new.txt"]
    );
    assert!(group_paths(&panel, &alpha, ChangeGroup::Staged, &mut cx).is_empty());
    assert_eq!(
        group_paths(&panel, &beta, ChangeGroup::Changes, &mut cx),
        ["src/main.rs"]
    );

    // Both commit editors exist at the same time, each on its own buffer.
    assert_ne!(
        commit_buffer(&panel, &alpha, &mut cx),
        commit_buffer(&panel, &beta, &mut cx)
    );
    panel.read_with(&cx, |panel, _| {
        let editor_rows = panel
            .multi_repository
            .row_keys
            .iter()
            .filter(|key| key.kind == RowKeyKind::CommitEditor)
            .map(|key| key.repository.clone())
            .collect::<Vec<_>>();
        assert_eq!(editor_rows, [alpha.clone(), beta.clone()]);
    });

    // The whole view, with both sections and editors, lays out and paints.
    cx.draw(point(px(0.), px(0.)), size(px(420.), px(900.)), |_, _| {
        panel.clone().into_any_element()
    });
}

#[gpui::test]
async fn test_stage_all_only_touches_its_own_repository(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (_project, _workspace, panel, mut cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));

    panel.update(&mut cx, |panel, cx| {
        panel.stage_all_in_repository_section(&alpha, cx);
    });
    settle(&mut cx);

    assert_eq!(
        index_text(&fs, ALPHA_GIT, "src/main.rs").as_deref(),
        Some("fn alpha() { changed }\n")
    );
    assert_eq!(
        index_text(&fs, ALPHA_GIT, "new.txt").as_deref(),
        Some("new in alpha\n")
    );
    assert_eq!(
        index_text(&fs, BETA_GIT, "src/main.rs").as_deref(),
        Some("fn beta() {}\n")
    );
    assert_eq!(
        group_paths(&panel, &alpha, ChangeGroup::Staged, &mut cx),
        ["new.txt", "src/main.rs"]
    );
    assert!(group_paths(&panel, &alpha, ChangeGroup::Changes, &mut cx).is_empty());
    assert!(group_paths(&panel, &alpha, ChangeGroup::Untracked, &mut cx).is_empty());
    assert!(group_paths(&panel, &beta, ChangeGroup::Staged, &mut cx).is_empty());
    assert_eq!(
        group_paths(&panel, &beta, ChangeGroup::Changes, &mut cx),
        ["src/main.rs"]
    );

    panel.update(&mut cx, |panel, cx| {
        panel.unstage_all_in_repository_section(&alpha, cx);
    });
    settle(&mut cx);
    assert_eq!(
        index_text(&fs, ALPHA_GIT, "src/main.rs").as_deref(),
        Some("fn alpha() {}\n")
    );
    assert_eq!(index_text(&fs, ALPHA_GIT, "new.txt"), None);
    assert!(group_paths(&panel, &alpha, ChangeGroup::Staged, &mut cx).is_empty());
}

#[gpui::test]
async fn test_commit_only_changes_its_own_repository_and_draft(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (_project, _workspace, panel, mut cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));

    set_draft(&panel, &alpha, "Commit for alpha", &mut cx);
    set_draft(&panel, &beta, "Draft for beta", &mut cx);
    panel.update(&mut cx, |panel, cx| {
        panel.stage_all_in_repository_section(&alpha, cx);
    });
    settle(&mut cx);

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.commit_repository_section(&alpha, window, cx);
    });
    settle(&mut cx);
    assert_eq!(commit_count(&fs, ALPHA_GIT), 1);
    assert_eq!(commit_count(&fs, BETA_GIT), 0);
    assert_eq!(draft(&panel, &alpha, &mut cx), "");
    assert_eq!(draft(&panel, &beta, &mut cx), "Draft for beta");
    assert_eq!(notice(&panel, &alpha, &mut cx), None);

    // With nothing staged the commit does not run and offers to stage.
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.commit_repository_section(&beta, window, cx);
    });
    settle(&mut cx);
    assert_eq!(
        notice(&panel, &beta, &mut cx),
        Some(SectionNotice::NothingStaged)
    );
    assert_eq!(commit_count(&fs, BETA_GIT), 0);
    assert_eq!(draft(&panel, &beta, &mut cx), "Draft for beta");
    assert_eq!(
        index_text(&fs, BETA_GIT, "src/main.rs").as_deref(),
        Some("fn beta() {}\n")
    );

    // A commit that git rejects keeps the message.
    panel.update(&mut cx, |panel, cx| {
        panel.stage_all_in_repository_section(&beta, cx);
    });
    settle(&mut cx);
    assert_eq!(notice(&panel, &beta, &mut cx), None);
    fs.with_git_state(Path::new(BETA_GIT), false, |state| {
        state.index_contents = state.head_contents.clone();
    })
    .expect("fake repository should exist");
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.commit_repository_section(&beta, window, cx);
    });
    settle(&mut cx);
    assert!(matches!(
        notice(&panel, &beta, &mut cx),
        Some(SectionNotice::Error(_))
    ));
    assert_eq!(commit_count(&fs, BETA_GIT), 0);
    assert_eq!(draft(&panel, &beta, &mut cx), "Draft for beta");
    assert_eq!(commit_count(&fs, ALPHA_GIT), 1);
}

#[gpui::test]
async fn test_equal_file_names_resolve_to_the_right_repository(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (project, workspace, panel, mut cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));
    let main_rs = repo_path("src/main.rs");

    // Staging the row of one repository leaves the same path in the other alone.
    panel.update(&mut cx, |panel, cx| {
        panel.change_section_paths_stage(&beta, vec![main_rs.clone()], true, cx);
    });
    settle(&mut cx);
    assert_eq!(
        index_text(&fs, BETA_GIT, "src/main.rs").as_deref(),
        Some("fn beta() { changed }\n")
    );
    assert_eq!(
        index_text(&fs, ALPHA_GIT, "src/main.rs").as_deref(),
        Some("fn alpha() {}\n")
    );

    // The project-wide diff tabs follow the repository of the clicked row,
    // whatever repository was active before.
    repository(&panel, &beta, &mut cx).update(&mut cx, |repository, cx| {
        repository.set_as_active_repository(cx);
    });
    settle(&mut cx);
    let untracked_entry = panel.read_with(&cx, |panel, _| {
        panel
            .multi_repository
            .section_entry(&alpha, ChangeGroup::Untracked, &repo_path("new.txt"))
            .expect("alpha should list its untracked file")
    });
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.open_section_entry(
            &alpha,
            ChangeGroup::Untracked,
            &untracked_entry,
            false,
            window,
            cx,
        );
    });
    settle(&mut cx);
    let project_diff_repository = workspace.read_with(&cx, |workspace, cx| {
        let project_diff = workspace
            .item_of_type::<ProjectDiff>(cx)
            .expect("the project diff should be open");
        project_diff
            .read(cx)
            .repo(cx)
            .expect("the project diff should show a repository")
            .read(cx)
            .work_directory_abs_path
            .clone()
    });
    assert_eq!(project_diff_repository, alpha);
    project.read_with(&cx, |project, cx| {
        let active_repository = project
            .active_repository(cx)
            .expect("a repository should be active");
        assert_eq!(active_repository.read(cx).work_directory_abs_path, alpha);
    });

    // A single-file diff is bound to the repository of its row.
    let staged_entry = panel.read_with(&cx, |panel, _| {
        panel
            .multi_repository
            .section_entry(&beta, ChangeGroup::Staged, &main_rs)
            .expect("beta should list its staged file")
    });
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.open_section_entry(&beta, ChangeGroup::Staged, &staged_entry, true, window, cx);
    });
    settle(&mut cx);
    let file_diff_paths = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .items_of_type::<SoloDiffView>(cx)
            .filter_map(|view| view.read(cx).tab_tooltip_text(cx))
            .map(|path| path.to_string())
            .collect::<Vec<_>>()
    });
    assert_eq!(file_diff_paths.len(), 1);
    assert!(file_diff_paths[0].contains("beta"), "{file_diff_paths:?}");
    assert!(!file_diff_paths[0].contains("alpha"), "{file_diff_paths:?}");
}

#[gpui::test]
async fn test_started_commit_keeps_its_repository_when_focus_moves(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (_project, _workspace, panel, mut cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));

    set_draft(&panel, &alpha, "Commit for alpha", &mut cx);
    set_draft(&panel, &beta, "Draft for beta", &mut cx);
    panel.update(&mut cx, |panel, cx| {
        panel.stage_all_in_repository_section(&alpha, cx);
        panel.stage_all_in_repository_section(&beta, cx);
    });
    settle(&mut cx);

    let repository_beta = repository(&panel, &beta, &mut cx);
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.set_multi_repository_target(&alpha, cx);
        panel.commit_repository_section(&alpha, window, cx);

        // Before the commit has run, a file of the other project is opened
        // (which makes its repository the active one) and that repository's
        // commit editor takes focus.
        repository_beta.update(cx, |repository, cx| {
            repository.set_as_active_repository(cx);
        });
        let beta_editor = panel
            .multi_repository
            .section_states
            .get(&beta)
            .and_then(|state| state.commit_editor.clone())
            .expect("beta should have a commit editor");
        window.focus(&beta_editor.focus_handle(cx), cx);
    });
    settle(&mut cx);

    assert_eq!(commit_count(&fs, ALPHA_GIT), 1);
    assert_eq!(commit_count(&fs, BETA_GIT), 0);
    assert_eq!(draft(&panel, &alpha, &mut cx), "");
    assert_eq!(draft(&panel, &beta, &mut cx), "Draft for beta");
    assert_eq!(
        group_paths(&panel, &beta, ChangeGroup::Staged, &mut cx),
        ["src/main.rs"]
    );
}

#[gpui::test]
async fn test_keyboard_actions_follow_the_section_not_the_active_repository(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (project, _workspace, panel, mut cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.focus_handle.focus(window, cx);
        panel.set_multi_repository_target(&beta, cx);
    });
    settle(&mut cx);

    // Something outside the panel activates the other repository.
    repository(&panel, &alpha, &mut cx).update(&mut cx, |repository, cx| {
        repository.set_as_active_repository(cx);
    });
    settle(&mut cx);
    project.read_with(&cx, |project, cx| {
        let active_repository = project
            .active_repository(cx)
            .expect("a repository should be active");
        assert_eq!(active_repository.read(cx).work_directory_abs_path, alpha);
    });
    panel.read_with(&cx, |panel, _| {
        assert_eq!(panel.multi_repository.target, Some(beta.clone()));
    });

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.multi_repository_stage_all(&StageAll, window, cx);
    });
    settle(&mut cx);
    assert_eq!(
        index_text(&fs, BETA_GIT, "src/main.rs").as_deref(),
        Some("fn beta() { changed }\n")
    );
    assert_eq!(
        index_text(&fs, ALPHA_GIT, "src/main.rs").as_deref(),
        Some("fn alpha() {}\n")
    );
    assert_eq!(index_text(&fs, ALPHA_GIT, "new.txt"), None);

    set_draft(&panel, &alpha, "Draft for alpha", &mut cx);
    set_draft(&panel, &beta, "Commit for beta", &mut cx);
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.multi_repository_commit(&Commit, window, cx);
    });
    settle(&mut cx);
    assert_eq!(commit_count(&fs, BETA_GIT), 1);
    assert_eq!(commit_count(&fs, ALPHA_GIT), 0);
    assert_eq!(draft(&panel, &alpha, &mut cx), "Draft for alpha");

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.multi_repository_fetch(&git::Fetch, window, cx);
    });
    settle(&mut cx);
    let fetch_count = |dot_git: &str| {
        fs.with_git_state(Path::new(dot_git), false, |state| {
            state.fetches.lock().len()
        })
        .expect("fake repository should exist")
    };
    assert_eq!(fetch_count(BETA_GIT), 1);
    assert_eq!(fetch_count(ALPHA_GIT), 0);
}

#[gpui::test]
async fn test_drafts_and_collapsed_sections_survive_a_restored_workspace(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (_project, _workspace, panel, mut visual_cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));

    set_draft(&panel, &alpha, "Draft for alpha", &mut visual_cx);
    set_draft(&panel, &beta, "Draft for beta", &mut visual_cx);

    // Switching the active repository back and forth loses nothing.
    for key in [&beta, &alpha, &beta] {
        repository(&panel, key, &mut visual_cx).update(&mut visual_cx, |repository, cx| {
            repository.set_as_active_repository(cx);
        });
        settle(&mut visual_cx);
    }
    assert_eq!(draft(&panel, &alpha, &mut visual_cx), "Draft for alpha");
    assert_eq!(draft(&panel, &beta, &mut visual_cx), "Draft for beta");

    panel.update_in(&mut visual_cx, |panel, window, cx| {
        panel.set_repository_section_collapsed(&beta, true, window, cx);
        panel.set_section_group_collapsed(&alpha, ChangeGroup::Untracked, true, cx);
    });
    let (commit_messages, view_state) = panel.read_with(&visual_cx, |panel, cx| {
        (
            panel.serialized_commit_messages(cx),
            panel.multi_repository.serialized(),
        )
    });
    assert_eq!(
        commit_messages
            .get(ALPHA)
            .and_then(|draft| draft.message.as_deref()),
        Some("Draft for alpha")
    );
    assert_eq!(
        commit_messages
            .get(BETA)
            .and_then(|draft| draft.message.as_deref()),
        Some("Draft for beta")
    );
    assert!(view_state.collapsed_repositories.contains(BETA));
    assert!(!view_state.collapsed_repositories.contains(ALPHA));
    let restored_state = SectionState::restored(Some(&view_state), &alpha);
    assert!(!restored_state.collapsed);
    assert!(
        restored_state
            .collapsed_groups
            .contains(&ChangeGroup::Untracked)
    );
    assert!(SectionState::restored(Some(&view_state), &beta).collapsed);

    // A new workspace over the same folders gets every draft back.
    let serialized_panel = SerializedGitPanel {
        commit_messages,
        ..Default::default()
    };
    let (_project, _workspace, restored_panel, mut restored_cx) =
        open_panel(fs, &[ALPHA, BETA], Some(serialized_panel), cx).await;
    assert_eq!(
        draft(&restored_panel, &alpha, &mut restored_cx),
        "Draft for alpha"
    );
    assert_eq!(
        draft(&restored_panel, &beta, &mut restored_cx),
        "Draft for beta"
    );
}

#[gpui::test]
async fn test_sections_follow_added_and_removed_folders(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    fs.insert_tree(
        path!("/elsewhere/alpha"),
        json!({
            ".git": {},
            "notes.md": "notes\n",
        }),
    )
    .await;
    let (project, _workspace, panel, mut cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    let beta = repository_key(BETA);
    let other_alpha = repository_key(path!("/elsewhere/alpha"));

    // A third folder shows up as a third section. Its name collides with an
    // existing one, so both are told apart by their paths.
    project
        .update(&mut cx, |project, cx| {
            project.find_or_create_worktree(path!("/elsewhere/alpha"), true, cx)
        })
        .await
        .expect("the folder should be added");
    settle(&mut cx);
    let names = section_names(&panel, &mut cx);
    assert_eq!(names.len(), 3);
    assert!(names.contains(&"beta".to_string()), "{names:?}");
    let unique_names = names.iter().collect::<HashSet<_>>();
    assert_eq!(unique_names.len(), 3, "{names:?}");
    assert_eq!(
        group_paths(&panel, &other_alpha, ChangeGroup::Untracked, &mut cx),
        ["notes.md"]
    );

    // The draft of a removed folder is kept for when it comes back.
    set_draft(&panel, &other_alpha, "Draft for the other alpha", &mut cx);
    set_draft(&panel, &beta, "Draft for beta", &mut cx);
    let worktree_id = |path: &str, cx: &mut VisualTestContext| {
        project.read_with(cx, |project, cx| {
            project
                .worktrees(cx)
                .find(|worktree| worktree.read(cx).abs_path().as_ref() == Path::new(path))
                .expect("the folder should be a root of the project")
                .read(cx)
                .id()
        })
    };
    let other_alpha_id = worktree_id(path!("/elsewhere/alpha"), &mut cx);
    project.update(&mut cx, |project, cx| {
        project.remove_worktree(other_alpha_id, cx);
    });
    settle(&mut cx);
    assert_eq!(section_names(&panel, &mut cx), ["alpha", "beta"]);
    assert_eq!(draft(&panel, &beta, &mut cx), "Draft for beta");
    panel.read_with(&cx, |panel, _| {
        let kept_draft = panel
            .pending_commit_message_restores
            .get(path!("/elsewhere/alpha"))
            .and_then(|draft| draft.message.clone());
        assert_eq!(kept_draft.as_deref(), Some("Draft for the other alpha"));
    });

    project
        .update(&mut cx, |project, cx| {
            project.find_or_create_worktree(path!("/elsewhere/alpha"), true, cx)
        })
        .await
        .expect("the folder should be added again");
    settle(&mut cx);
    assert_eq!(section_names(&panel, &mut cx).len(), 3);
    assert_eq!(
        draft(&panel, &other_alpha, &mut cx),
        "Draft for the other alpha"
    );

    // With one repository left the panel goes back to its regular view.
    for path in [path!("/elsewhere/alpha"), ALPHA] {
        let id = worktree_id(path, &mut cx);
        project.update(&mut cx, |project, cx| project.remove_worktree(id, cx));
        settle(&mut cx);
    }
    panel.read_with(&cx, |panel, cx| {
        assert!(!panel.is_multi_repository_mode(cx));
        assert!(!panel.shows_multi_repository_view(cx));
        assert_eq!(panel.multi_repository_changes_count(cx), None);
    });
}

#[gpui::test]
async fn test_sections_refresh_after_changes_made_outside_the_panel(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (_project, _workspace, panel, mut cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));

    panel.update(&mut cx, |panel, cx| {
        panel.set_multi_repository_target(&alpha, cx);
    });

    // Another tool edits the working tree and the index of the repository
    // that is not the target of the panel.
    fs.insert_file(path!("/root/beta/extra.txt"), b"extra\n".to_vec())
        .await;
    fs.set_index_for_repo(
        Path::new(BETA_GIT),
        &[("src/main.rs", "fn beta() { changed }\n".to_string())],
    );
    settle(&mut cx);

    assert_eq!(
        group_paths(&panel, &beta, ChangeGroup::Untracked, &mut cx),
        ["extra.txt"]
    );
    assert_eq!(
        group_paths(&panel, &beta, ChangeGroup::Staged, &mut cx),
        ["src/main.rs"]
    );
    assert!(group_paths(&panel, &beta, ChangeGroup::Changes, &mut cx).is_empty());
    assert_eq!(
        group_paths(&panel, &alpha, ChangeGroup::Changes, &mut cx),
        ["src/main.rs"]
    );
}

#[gpui::test]
async fn test_change_groups_and_branch_states(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "alpha": {
                ".git": {},
                "partial.txt": "worktree\n",
                "conflict.txt": "<<<<<<< ours\n",
                "untracked.txt": "new\n",
                "staged.txt": "staged\n",
            },
            "beta": {
                ".git": {},
                "first.txt": "first\n",
            },
        }),
    )
    .await;
    // `beta` has no commits: nothing is in HEAD or the index.
    fs.set_head_for_repo(
        Path::new(ALPHA_GIT),
        &[
            ("partial.txt", "head\n".to_string()),
            ("conflict.txt", "base\n".to_string()),
            ("deleted.txt", "gone\n".to_string()),
            ("staged.txt", "head\n".to_string()),
        ],
        "deadbeef",
    );
    fs.set_index_for_repo(
        Path::new(ALPHA_GIT),
        &[
            ("partial.txt", "index\n".to_string()),
            ("conflict.txt", "base\n".to_string()),
            ("deleted.txt", "gone\n".to_string()),
            ("staged.txt", "staged\n".to_string()),
        ],
    );
    fs.set_unmerged_paths_for_repo(
        Path::new(ALPHA_GIT),
        &[(
            repo_path("conflict.txt"),
            UnmergedStatus {
                first_head: UnmergedStatusCode::Updated,
                second_head: UnmergedStatusCode::Updated,
            },
        )],
    );
    fs.set_branch_name(Path::new(ALPHA_GIT), None::<String>);
    fs.set_branch_name(Path::new(BETA_GIT), Some("main"));

    let (_project, _workspace, panel, mut cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));

    assert_eq!(
        group_paths(&panel, &alpha, ChangeGroup::Conflicts, &mut cx),
        ["conflict.txt"]
    );
    assert_eq!(
        group_paths(&panel, &alpha, ChangeGroup::Staged, &mut cx),
        ["partial.txt", "staged.txt"]
    );
    assert_eq!(
        group_paths(&panel, &alpha, ChangeGroup::Changes, &mut cx),
        ["deleted.txt", "partial.txt"]
    );
    assert_eq!(
        group_paths(&panel, &alpha, ChangeGroup::Untracked, &mut cx),
        ["untracked.txt"]
    );
    assert_eq!(
        group_paths(&panel, &beta, ChangeGroup::Untracked, &mut cx),
        ["first.txt"]
    );
    panel.read_with(&cx, |panel, cx| {
        // A partially staged file is listed twice but counted once.
        let section = panel
            .multi_repository
            .section(&alpha)
            .expect("alpha should have a section");
        assert_eq!(section.change_count, 5);
        assert_eq!(
            section.stageable_paths(),
            [
                repo_path("deleted.txt"),
                repo_path("partial.txt"),
                repo_path("untracked.txt")
            ]
        );

        // Detached HEAD and a branch without an upstream.
        let alpha_repository = section.repository.read(cx);
        assert!(alpha_repository.branch.is_none());
        let beta_repository = panel
            .multi_repository
            .section(&beta)
            .expect("beta should have a section")
            .repository
            .read(cx);
        let beta_branch = beta_repository
            .branch
            .as_ref()
            .expect("beta should be on a branch");
        assert_eq!(
            branch_label(Some(beta_branch), beta_repository.head_commit.as_ref()),
            "main"
        );
        assert!(beta_branch.upstream.is_none());
    });

    // Committing is refused while a conflict is unresolved, and Stage All
    // does not mark the conflict as resolved.
    set_draft(&panel, &alpha, "Merge", &mut cx);
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.commit_repository_section(&alpha, window, cx);
    });
    settle(&mut cx);
    assert_eq!(
        notice(&panel, &alpha, &mut cx),
        Some(SectionNotice::UnresolvedConflicts)
    );
    assert_eq!(commit_count(&fs, ALPHA_GIT), 0);
    panel.update(&mut cx, |panel, cx| {
        panel.stage_all_in_repository_section(&alpha, cx);
    });
    settle(&mut cx);
    assert_eq!(
        index_text(&fs, ALPHA_GIT, "conflict.txt").as_deref(),
        Some("base\n")
    );
    assert_eq!(
        index_text(&fs, ALPHA_GIT, "partial.txt").as_deref(),
        Some("worktree\n")
    );

    // Pulling a detached HEAD reports the problem in its own section.
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.pull_repository_section(&alpha, false, window, cx);
    });
    settle(&mut cx);
    assert!(matches!(
        notice(&panel, &alpha, &mut cx),
        Some(SectionNotice::Error(_))
    ));
    assert_eq!(notice(&panel, &beta, &mut cx), None);

    cx.draw(point(px(0.), px(0.)), size(px(420.), px(900.)), |_, _| {
        panel.clone().into_any_element()
    });
}

#[gpui::test]
async fn test_setting_and_single_repository_use_the_regular_view(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (_project, _workspace, panel, mut visual_cx) =
        open_panel(fs.clone(), &[ALPHA, BETA], None, cx).await;
    panel.read_with(&visual_cx, |panel, cx| {
        assert!(panel.shows_multi_repository_view(cx));
    });

    visual_cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .git_panel
                    .get_or_insert_default()
                    .multi_repository_view = Some(false);
            })
        });
    });
    settle(&mut visual_cx);
    panel.read_with(&visual_cx, |panel, cx| {
        assert!(!panel.shows_multi_repository_view(cx));
        assert_eq!(panel.multi_repository_changes_count(cx), None);
    });

    visual_cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .git_panel
                    .get_or_insert_default()
                    .multi_repository_view = Some(true);
            })
        });
    });
    settle(&mut visual_cx);
    panel.read_with(&visual_cx, |panel, cx| {
        assert!(panel.shows_multi_repository_view(cx));
    });

    // A workspace with a single repository never uses the sections.
    let (_project, _workspace, single_panel, single_cx) = open_panel(fs, &[ALPHA], None, cx).await;
    single_panel.read_with(&single_cx, |panel, cx| {
        assert!(!panel.is_multi_repository_mode(cx));
        assert!(!panel.shows_multi_repository_view(cx));
    });
}

#[gpui::test]
async fn test_keyboard_navigation_moves_across_sections(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = two_repositories(cx).await;
    let (_project, _workspace, panel, mut cx) = open_panel(fs, &[ALPHA, BETA], None, cx).await;
    let (alpha, beta) = (repository_key(ALPHA), repository_key(BETA));

    let selected = |panel: &Entity<GitPanel>, cx: &mut VisualTestContext| {
        panel.read_with(cx, |panel, _| panel.multi_repository.selected.clone())
    };
    let header = |repository: &RepositoryKey| RowKey {
        repository: repository.clone(),
        kind: RowKeyKind::Header,
    };

    panel.update(&mut cx, |panel, cx| {
        panel.move_multi_repository_selection(true, cx);
    });
    assert_eq!(selected(&panel, &mut cx), Some(header(&alpha)));

    // "Changes" group, its file, "Untracked" group, its file, next header.
    for _ in 0..5 {
        panel.update(&mut cx, |panel, cx| {
            panel.move_multi_repository_selection(true, cx);
        });
    }
    assert_eq!(selected(&panel, &mut cx), Some(header(&beta)));
    panel.read_with(&cx, |panel, _| {
        assert_eq!(panel.multi_repository.target, Some(beta.clone()));
    });

    // Collapsing a section hides its rows and its commit editor only.
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.set_selected_multi_repository_row_collapsed(true, window, cx);
    });
    panel.read_with(&cx, |panel, _| {
        let rows_of = |repository: &RepositoryKey| {
            panel
                .multi_repository
                .row_keys
                .iter()
                .filter(|key| &key.repository == repository)
                .count()
        };
        assert_eq!(rows_of(&beta), 1);
        assert_eq!(rows_of(&alpha), 6);
    });

    panel.update(&mut cx, |panel, cx| {
        panel.move_multi_repository_selection(false, cx);
    });
    assert_eq!(
        selected(&panel, &mut cx),
        Some(RowKey {
            repository: alpha,
            kind: RowKeyKind::File(ChangeGroup::Untracked, repo_path("new.txt")),
        })
    );
}

/// Runs against real repositories in a temporary directory, with the real
/// `git` binary and local bare repositories as remotes.
mod real_git {
    use super::*;
    use fs::RealFs;
    use std::process::Command;
    use util::test::TempTree;

    #[allow(clippy::disallowed_methods)]
    fn run_git(work_dir: &Path, args: &[&str]) -> std::process::Output {
        Command::new("git")
            .current_dir(work_dir)
            .env("GIT_CONFIG_GLOBAL", "")
            .env("GIT_CONFIG_SYSTEM", "")
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@zed.dev")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@zed.dev")
            .args(args)
            .output()
            .expect("git should be installed")
    }

    #[track_caller]
    fn git(work_dir: &Path, args: &[&str]) -> String {
        let output = run_git(work_dir, args);
        assert!(
            output.status.success(),
            "git {args:?} failed in {work_dir:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn configure_repository(dir: &Path) {
        for (key, value) in [
            ("user.name", "test"),
            ("user.email", "test@zed.dev"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            git(dir, &["config", key, value]);
        }
    }

    fn init_repository(dir: &Path, remote: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::create_dir_all(remote).unwrap();
        git(remote, &["init", "--bare", "-b", "main"]);
        git(dir, &["init", "-b", "main"]);
        configure_repository(dir);
        std::fs::write(dir.join("notes.txt"), "base\n").unwrap();
        std::fs::write(dir.join("old.txt"), "old\n").unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-m", "Initial commit"]);
        git(dir, &["remote", "add", "origin", remote.to_str().unwrap()]);
        git(dir, &["push", "-u", "origin", "main"]);
    }

    fn head(dir: &Path) -> String {
        git(dir, &["rev-parse", "HEAD"])
    }

    fn staged_files(dir: &Path) -> Vec<String> {
        git(dir, &["diff", "--cached", "--name-only"])
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Git processes and file system events complete in real time, so this
    /// polls instead of relying on the deterministic executor alone.
    #[allow(clippy::disallowed_methods)]
    async fn wait_for(
        project: &Entity<Project>,
        cx: &mut VisualTestContext,
        what: &str,
        mut condition: impl FnMut(&mut VisualTestContext) -> bool,
    ) {
        for _ in 0..600 {
            settle(cx);
            if condition(cx) {
                return;
            }
            let repositories = project.read_with(cx, |project, cx| {
                project
                    .repositories(cx)
                    .values()
                    .cloned()
                    .collect::<Vec<_>>()
            });
            for repository in repositories {
                repository
                    .update(cx, |repository, _| repository.barrier())
                    .await
                    .ok();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("timed out waiting for {what}");
    }

    fn key_named(
        panel: &Entity<GitPanel>,
        name: &str,
        cx: &mut VisualTestContext,
    ) -> Option<RepositoryKey> {
        panel.read_with(cx, |panel, _| {
            panel
                .multi_repository
                .sections
                .iter()
                .find(|section| section.key.file_name().is_some_and(|file| file == name))
                .map(|section| section.key.clone())
        })
    }

    fn has_commit_editor(
        panel: &Entity<GitPanel>,
        key: &RepositoryKey,
        cx: &mut VisualTestContext,
    ) -> bool {
        panel.read_with(cx, |panel, _| {
            panel
                .multi_repository
                .section_states
                .get(key)
                .is_some_and(|state| state.commit_editor.is_some())
        })
    }

    fn branch_name(
        panel: &Entity<GitPanel>,
        key: &RepositoryKey,
        cx: &mut VisualTestContext,
    ) -> Option<String> {
        repository(panel, key, cx).read_with(cx, |repository, _| {
            repository
                .branch
                .as_ref()
                .map(|branch| branch.name().to_string())
        })
    }

    #[gpui::test]
    async fn test_real_repositories_stay_isolated(cx: &mut TestAppContext) {
        init_test(cx);
        cx.executor().allow_parking();

        // Folder names with spaces and non-ASCII characters on purpose.
        let root = TempTree::new(json!({}));
        // Git does not accept the verbatim (`\\?\`) form of Windows paths.
        let root_path = util::paths::SanitizedPath::new(root.path())
            .as_path()
            .to_path_buf();
        let first = root_path.join("repo one");
        let second = root_path.join("ąžuolas š");
        let linked = root_path.join("repo one linked");
        let unborn = root_path.join("unborn");
        let first_remote = root_path.join("remotes").join("repo one.git");
        let second_remote = root_path.join("remotes").join("ąžuolas.git");
        init_repository(&first, &first_remote);
        init_repository(&second, &second_remote);
        // A linked worktree: its own working copy and index, but the Git
        // database of `first`.
        git(
            &first,
            &[
                "worktree",
                "add",
                "-b",
                "feature",
                linked.to_str().unwrap(),
                "main",
            ],
        );
        std::fs::create_dir_all(&unborn).unwrap();
        git(&unborn, &["init", "-b", "main"]);
        std::fs::write(unborn.join("first.txt"), "first\n").unwrap();

        // The same file name is changed in three working copies.
        std::fs::write(first.join("notes.txt"), "first changed\n").unwrap();
        std::fs::write(first.join("new file.txt"), "new\n").unwrap();
        std::fs::remove_file(first.join("old.txt")).unwrap();
        std::fs::write(second.join("notes.txt"), "second changed\n").unwrap();
        std::fs::write(linked.join("notes.txt"), "linked changed\n").unwrap();

        let project = Project::test(
            RealFs::new(None, cx.executor()),
            [
                first.as_path(),
                second.as_path(),
                linked.as_path(),
                unborn.as_path(),
            ],
            cx,
        )
        .await;
        let (project, _workspace, panel, mut cx) = open_panel_for_project(project, None, cx);

        let names = ["repo one", "ąžuolas š", "repo one linked", "unborn"];
        wait_for(&project, &mut cx, "a section per repository", |cx| {
            names.iter().all(|name| {
                key_named(&panel, name, cx).is_some_and(|key| has_commit_editor(&panel, &key, cx))
            })
        })
        .await;
        let first_key = key_named(&panel, "repo one", &mut cx).unwrap();
        let second_key = key_named(&panel, "ąžuolas š", &mut cx).unwrap();
        let linked_key = key_named(&panel, "repo one linked", &mut cx).unwrap();
        let unborn_key = key_named(&panel, "unborn", &mut cx).unwrap();
        assert_eq!(section_names(&panel, &mut cx).len(), 4);

        wait_for(&project, &mut cx, "the initial statuses", |cx| {
            group_paths(&panel, &first_key, ChangeGroup::Changes, cx) == ["notes.txt", "old.txt"]
                && group_paths(&panel, &first_key, ChangeGroup::Untracked, cx) == ["new file.txt"]
                && group_paths(&panel, &second_key, ChangeGroup::Changes, cx) == ["notes.txt"]
                && group_paths(&panel, &linked_key, ChangeGroup::Changes, cx) == ["notes.txt"]
                && group_paths(&panel, &unborn_key, ChangeGroup::Untracked, cx) == ["first.txt"]
        })
        .await;
        assert_eq!(
            branch_name(&panel, &first_key, &mut cx).as_deref(),
            Some("main")
        );
        assert_eq!(
            branch_name(&panel, &linked_key, &mut cx).as_deref(),
            Some("feature")
        );

        // Stage All in one repository does not touch any other index, not
        // even the one of the worktree that shares its Git database.
        panel.update(&mut cx, |panel, cx| {
            panel.stage_all_in_repository_section(&first_key, cx);
        });
        wait_for(
            &project,
            &mut cx,
            "the first repository to be staged",
            |cx| group_paths(&panel, &first_key, ChangeGroup::Staged, cx).len() == 3,
        )
        .await;
        assert_eq!(
            staged_files(&first),
            ["new file.txt", "notes.txt", "old.txt"]
        );
        assert!(staged_files(&second).is_empty());
        assert!(staged_files(&linked).is_empty());

        // Commit changes HEAD of that repository only and clears only its draft.
        let (first_head, second_head, linked_head) = (head(&first), head(&second), head(&linked));
        set_draft(&panel, &first_key, "Change the first repository", &mut cx);
        set_draft(&panel, &second_key, "Draft for the second", &mut cx);
        set_draft(
            &panel,
            &linked_key,
            "Draft for the linked worktree",
            &mut cx,
        );
        panel.update_in(&mut cx, |panel, window, cx| {
            panel.commit_repository_section(&first_key, window, cx);
        });
        wait_for(
            &project,
            &mut cx,
            "the commit in the first repository",
            |cx| head(&first) != first_head && draft(&panel, &first_key, cx).is_empty(),
        )
        .await;
        assert_eq!(
            git(&first, &["log", "-1", "--format=%s"]),
            "Change the first repository"
        );
        assert_eq!(head(&second), second_head);
        assert_eq!(head(&linked), linked_head);
        assert_eq!(draft(&panel, &second_key, &mut cx), "Draft for the second");
        assert_eq!(
            draft(&panel, &linked_key, &mut cx),
            "Draft for the linked worktree"
        );
        assert_eq!(notice(&panel, &first_key, &mut cx), None);

        // Push reaches the bare remote of that repository only.
        let first_head = head(&first);
        panel.update_in(&mut cx, |panel, window, cx| {
            panel.push_repository_section(&first_key, false, false, window, cx);
        });
        wait_for(
            &project,
            &mut cx,
            "the push of the first repository",
            |_| git(&first_remote, &["rev-parse", "main"]) == first_head,
        )
        .await;
        assert_eq!(git(&second_remote, &["rev-parse", "main"]), second_head);

        // Pull brings a commit that somebody else pushed into the second
        // repository and leaves the first one where it was.
        let other_clone = root_path.join("other clone");
        git(
            &root_path,
            &[
                "clone",
                second_remote.to_str().unwrap(),
                other_clone.to_str().unwrap(),
            ],
        );
        configure_repository(&other_clone);
        std::fs::write(other_clone.join("remote.txt"), "from the remote\n").unwrap();
        git(&other_clone, &["add", "-A"]);
        git(&other_clone, &["commit", "-m", "Remote change"]);
        git(&other_clone, &["push", "origin", "main"]);
        let remote_head = head(&other_clone);
        panel.update_in(&mut cx, |panel, window, cx| {
            panel.pull_repository_section(&second_key, false, window, cx);
        });
        wait_for(
            &project,
            &mut cx,
            "the pull of the second repository",
            |_| head(&second) == remote_head,
        )
        .await;
        assert_eq!(head(&first), first_head);
        assert_eq!(draft(&panel, &second_key, &mut cx), "Draft for the second");

        // A detached HEAD in the linked worktree shows up in its section only.
        git(&linked, &["checkout", "--detach"]);
        wait_for(&project, &mut cx, "the detached HEAD", |cx| {
            branch_name(&panel, &linked_key, cx).is_none()
        })
        .await;
        assert_eq!(
            branch_name(&panel, &first_key, &mut cx).as_deref(),
            Some("main")
        );

        // A merge conflict is listed as a conflict and blocks the commit.
        git(&second, &["commit", "-am", "Local change"]);
        std::fs::write(other_clone.join("notes.txt"), "remote changed\n").unwrap();
        git(&other_clone, &["commit", "-am", "Conflicting change"]);
        git(&other_clone, &["push", "origin", "main"]);
        let merge = run_git(&second, &["pull", "--no-rebase", "origin", "main"]);
        assert!(!merge.status.success(), "the pull should conflict");
        wait_for(&project, &mut cx, "the conflict to be listed", |cx| {
            group_paths(&panel, &second_key, ChangeGroup::Conflicts, cx) == ["notes.txt"]
        })
        .await;
        let conflicted_head = head(&second);
        panel.update_in(&mut cx, |panel, window, cx| {
            panel.commit_repository_section(&second_key, window, cx);
        });
        settle(&mut cx);
        assert_eq!(
            notice(&panel, &second_key, &mut cx),
            Some(SectionNotice::UnresolvedConflicts)
        );
        assert_eq!(head(&second), conflicted_head);
        assert_eq!(draft(&panel, &second_key, &mut cx), "Draft for the second");
    }
}
