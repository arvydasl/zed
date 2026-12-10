//! Opening VS Code workspace files (`*.code-workspace`): the folders such a
//! file lists become the root folders of one project.

use anyhow::Context as _;
use fs::Fs;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use util::{ResultExt as _, paths::normalize_path};

const CODE_WORKSPACE_EXTENSION: &str = "code-workspace";

#[derive(Deserialize)]
struct CodeWorkspaceFile {
    #[serde(default)]
    folders: Vec<CodeWorkspaceFolder>,
}

#[derive(Deserialize)]
struct CodeWorkspaceFolder {
    /// Folders of remote workspaces have a `uri` instead of a `path`.
    path: Option<String>,
}

fn is_code_workspace_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(CODE_WORKSPACE_EXTENSION))
}

/// Replaces every VS Code workspace file in `abs_paths` with the folders it
/// lists, keeping the order and dropping duplicates.
///
/// A workspace file that cannot be read or lists no existing folder is kept
/// as it is, so it opens as a regular file and can be inspected.
pub async fn expand_code_workspace_files(abs_paths: Vec<PathBuf>, fs: &dyn Fs) -> Vec<PathBuf> {
    if !abs_paths.iter().any(|path| is_code_workspace_file(path)) {
        return abs_paths;
    }

    let mut expanded: Vec<PathBuf> = Vec::with_capacity(abs_paths.len());
    for abs_path in abs_paths {
        let folders = if is_code_workspace_file(&abs_path) {
            code_workspace_folders(&abs_path, fs)
                .await
                .log_err()
                .filter(|folders| !folders.is_empty())
        } else {
            None
        };
        for path in folders.unwrap_or_else(|| vec![abs_path]) {
            if !expanded.contains(&path) {
                expanded.push(path);
            }
        }
    }
    expanded
}

async fn code_workspace_folders(
    workspace_file: &Path,
    fs: &dyn Fs,
) -> anyhow::Result<Vec<PathBuf>> {
    let content = fs
        .load(workspace_file)
        .await
        .with_context(|| format!("reading workspace file {workspace_file:?}"))?;
    let workspace: CodeWorkspaceFile = settings::parse_json_with_comments(&content)
        .with_context(|| format!("parsing workspace file {workspace_file:?}"))?;
    let base_directory = workspace_file
        .parent()
        .with_context(|| format!("workspace file {workspace_file:?} has no parent directory"))?;

    let mut folders = Vec::new();
    for folder in workspace.folders {
        let Some(path) = folder.path else {
            log::warn!("skipping a folder without a local path in {workspace_file:?}");
            continue;
        };
        let path = Path::new(&path);
        let abs_path = if path.is_absolute() {
            normalize_path(path)
        } else {
            normalize_path(&base_directory.join(path))
        };
        if fs.is_dir(&abs_path).await {
            folders.push(abs_path);
        } else {
            log::warn!("skipping {abs_path:?} listed in {workspace_file:?}: not a folder");
        }
    }
    Ok(folders)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs::FakeFs;
    use gpui::TestAppContext;
    use serde_json::json;
    use util::path;

    #[gpui::test]
    async fn test_expands_folders_of_code_workspace_file(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        let absolute_folder = serde_json::to_string(path!("/home/elsewhere/absolute"))
            .expect("a path serializes to JSON");
        let workspace_file = format!(
            r#"{{
                // VS Code workspace files allow comments and trailing commas.
                "folders": [
                    {{ "path": "../Local projects/flutter/app" }},
                    {{ "name": "non ASCII", "path": "../Local projects/ąžuolas š" }},
                    {{ "path": "../missing" }},
                    {{ "uri": "vscode-remote://ssh-remote+host/home/user/project" }},
                    {{ "path": {absolute_folder} }},
                    {{ "path": "../Local projects/flutter/app" }},
                ],
                "settings": {{}},
            }}"#
        );
        fs.insert_tree(
            path!("/home"),
            json!({
                "workspaces": {
                    "all.code-workspace": workspace_file,
                    "broken.code-workspace": "{ not json",
                    "empty.code-workspace": "{ \"folders\": [] }",
                },
                "Local projects": {
                    "flutter": { "app": {} },
                    "ąžuolas š": {},
                },
                "elsewhere": { "absolute": {}, "single": {} },
            }),
        )
        .await;

        let expanded = expand_code_workspace_files(
            vec![
                PathBuf::from(path!("/home/elsewhere/single")),
                PathBuf::from(path!("/home/workspaces/all.code-workspace")),
            ],
            fs.as_ref(),
        )
        .await;
        assert_eq!(
            expanded,
            vec![
                PathBuf::from(path!("/home/elsewhere/single")),
                PathBuf::from(path!("/home/Local projects/flutter/app")),
                PathBuf::from(path!("/home/Local projects/ąžuolas š")),
                PathBuf::from(path!("/home/elsewhere/absolute")),
            ]
        );

        // Files that yield no folders still open as plain files.
        for unusable in ["broken.code-workspace", "empty.code-workspace"] {
            let workspace_file = Path::new(path!("/home/workspaces")).join(unusable);
            let expanded =
                expand_code_workspace_files(vec![workspace_file.clone()], fs.as_ref()).await;
            assert_eq!(expanded, vec![workspace_file]);
        }
    }

    #[gpui::test]
    async fn test_leaves_other_paths_untouched(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        let paths = vec![
            PathBuf::from(path!("/home/project")),
            PathBuf::from(path!("/home/project/notes.txt")),
        ];
        assert_eq!(
            expand_code_workspace_files(paths.clone(), fs.as_ref()).await,
            paths
        );
    }
}
