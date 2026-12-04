use crate::client::HerdrClient;
use anyhow::{Result, anyhow};
use serde::Deserialize;
use std::collections::HashMap;

const GIT_READ_FLAGS: &[&str] = &[
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "diff.autoRefreshIndex=false",
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RepoKey {
    pub machine: Option<String>,
    pub toplevel: String,
}

#[derive(Debug, Clone, Default)]
pub struct RepoSummary {
    pub toplevel: String,
    pub common_dir: String,
    pub repo_name: String,
    pub branch: String,
    pub ahead: usize,
    pub behind: usize,
    pub is_worktree: bool,
    pub changed_files: Vec<ChangedFile>,
    pub total_add: usize,
    pub total_del: usize,
}

#[derive(Debug, Clone)]
pub struct ChangedFile {
    pub path: String,
    pub status: char, // 'M', 'A', 'D', 'U'
    pub untracked: bool,
    pub add: usize,
    pub del: usize,
    pub binary: bool,
}

#[derive(Debug, Clone)]
pub struct WorktreeEntry {
    pub path: String,
    pub branch: Option<String>,
    pub is_main: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrLoadState {
    Loading,
    Ready,
    Unavailable(String),
}

#[derive(Debug, Clone)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: PrReviewState,
    pub is_draft: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrReviewState {
    ChangesRequested,
    AwaitingReview,
    Approved,
    Open,
    Draft,
}

impl PrReviewState {
    pub fn label(self) -> &'static str {
        match self {
            Self::ChangesRequested => "Changes requested",
            Self::AwaitingReview => "Awaiting review",
            Self::Approved => "Approved",
            Self::Open => "Open",
            Self::Draft => "Draft",
        }
    }

    pub fn sort_rank(self) -> u8 {
        match self {
            Self::ChangesRequested => 0,
            Self::AwaitingReview => 1,
            Self::Approved => 2,
            Self::Open => 3,
            Self::Draft => 4,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PrListResult {
    pub state: PrLoadState,
    pub repo: Option<String>,
    pub items: Vec<PullRequest>,
}

async fn run_git(
    client: &HerdrClient,
    args: &[&str],
    cwd: &str,
    on: Option<&str>,
) -> Result<(bool, String, String)> {
    let mut argv = Vec::with_capacity(1 + args.len());
    argv.push("git");
    argv.extend_from_slice(args);
    let res = client
        .machine_exec(&argv, Some(cwd), on, Some(15.0))
        .await?;
    Ok((res.code == Some(0), res.stdout, res.stderr))
}

fn normalize_path(p: &str) -> String {
    p.trim().replace('\\', "/").trim_end_matches('/').to_string()
}

fn repo_name_from_common(common: &str) -> String {
    let norm = normalize_path(common);
    let stripped = norm.strip_suffix("/.git").unwrap_or(&norm);
    let last = stripped.rsplit('/').next().unwrap_or(stripped);
    if last == ".bare" {
        stripped
            .strip_suffix("/.bare")
            .and_then(|s| s.rsplit('/').next())
            .unwrap_or("repo")
            .to_string()
    } else {
        last.trim_end_matches(".git").to_string()
    }
}

/// Inspect repository metadata + uncommitted changes via `herdr-core`'s `machine.exec`.
/// Works identically on Windows paths and remote SSH/WSL machines.
pub async fn inspect_repo(
    client: &HerdrClient,
    cwd: &str,
    on: Option<&str>,
) -> Result<Option<RepoSummary>> {
    if cwd.trim().is_empty() {
        return Ok(None);
    }
    let (ok_top, top_out, _) = run_git(
        client,
        &["rev-parse", "--path-format=absolute", "--show-toplevel"],
        cwd,
        on,
    )
    .await?;
    if !ok_top {
        return Ok(None);
    }
    let (ok_common, common_out, _) = run_git(
        client,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        cwd,
        on,
    )
    .await?;
    if !ok_common {
        return Ok(None);
    }

    let toplevel = normalize_path(&top_out);
    let common_dir = normalize_path(&common_out);
    let repo_name = repo_name_from_common(&common_dir);
    let is_worktree = common_dir != format!("{toplevel}/.git");

    let (ok_br, br_out, _) = run_git(client, &["symbolic-ref", "-q", "HEAD"], &toplevel, on).await?;
    let branch = if ok_br {
        br_out
            .trim()
            .strip_prefix("refs/heads/")
            .unwrap_or(br_out.trim())
            .to_string()
    } else {
        "(detached)".to_string()
    };

    let (ok_cnt, cnt_out, _) = run_git(
        client,
        &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
        &toplevel,
        on,
    )
    .await?;
    let (ahead, behind) = if ok_cnt {
        let mut parts = cnt_out.split_whitespace();
        let a = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let b = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        (a, b)
    } else {
        (0, 0)
    };

    let mut status_args = Vec::from(GIT_READ_FLAGS);
    status_args.extend_from_slice(&[
        "status",
        "--porcelain=v1",
        "-z",
        "--no-renames",
        "--untracked-files=all",
    ]);
    let (ok_st, st_out, _) = run_git(client, &status_args, &toplevel, on).await?;

    let mut stats: HashMap<String, (usize, usize, bool)> = HashMap::new();
    let mut numstat_args = Vec::from(GIT_READ_FLAGS);
    numstat_args.extend_from_slice(&["diff", "HEAD", "--numstat", "-z", "--no-renames"]);
    let (ok_ns, ns_out, _) = run_git(client, &numstat_args, &toplevel, on).await?;
    if ok_ns {
        for rec in ns_out.split('\0').filter(|s| !s.is_empty()) {
            let mut parts = rec.splitn(3, '\t');
            let (Some(a), Some(d), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            let binary = a == "-";
            let entry = stats.entry(path.to_string()).or_insert((0, 0, false));
            entry.0 += a.parse::<usize>().unwrap_or(0);
            entry.1 += d.parse::<usize>().unwrap_or(0);
            entry.2 |= binary;
        }
    }

    let mut changed_files = Vec::new();
    let mut total_add = 0;
    let mut total_del = 0;
    if ok_st {
        for rec in st_out.split('\0').filter(|s| s.len() >= 4).take(500) {
            let xy = &rec[0..2];
            let path = rec[3..].to_string();
            let untracked = xy == "??";
            let conflict = xy.contains('U') || xy == "AA" || xy == "DD";
            let status = if conflict {
                'U'
            } else if xy.contains('D') {
                'D'
            } else if untracked || xy.contains('A') {
                'A'
            } else {
                'M'
            };
            let (add, del, binary) = stats.get(&path).copied().unwrap_or((0, 0, false));
            total_add += add;
            total_del += del;
            changed_files.push(ChangedFile {
                path,
                status,
                untracked,
                add,
                del,
                binary,
            });
        }
    }

    Ok(Some(RepoSummary {
        toplevel,
        common_dir,
        repo_name,
        branch,
        ahead,
        behind,
        is_worktree,
        changed_files,
        total_add,
        total_del,
    }))
}

/// Load unified diff text for a single changed or untracked file.
pub async fn load_file_diff(
    client: &HerdrClient,
    repo_root: &str,
    path: &str,
    untracked: bool,
    on: Option<&str>,
) -> Result<Vec<String>> {
    if untracked {
        let full = format!("{}/{}", repo_root.trim_end_matches('/'), path);
        match client.file_read(&full, Some(repo_root), on, Some(1), Some(600)).await {
            Ok(res) => {
                let mut lines = vec![format!("@@ -0,0 +1,{} @@ (untracked file)", res.lines)];
                for l in res.text.lines().take(600) {
                    lines.push(format!("+{l}"));
                }
                return Ok(lines);
            }
            Err(_) => return Ok(vec!["(binary or unreadable untracked file)".into()]),
        }
    }
    let mut args = Vec::from(GIT_READ_FLAGS);
    args.extend_from_slice(&[
        "diff",
        "HEAD",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--",
        path,
    ]);
    let (ok, out, err) = run_git(client, &args, repo_root, on).await?;
    if !ok {
        return Err(anyhow!("git diff failed: {}", err.trim()));
    }
    let lines: Vec<String> = out.lines().map(|l| l.to_string()).collect();
    if let Some(idx) = lines.iter().position(|l| l.starts_with("@@")) {
        Ok(lines.into_iter().skip(idx).take(1200).collect())
    } else if lines.is_empty() {
        Ok(vec!["No text diff available".into()])
    } else {
        Ok(lines.into_iter().take(1200).collect())
    }
}

/// Stage all changes and create a commit in `repo_root`.
pub async fn git_commit_all(
    client: &HerdrClient,
    repo_root: &str,
    message: &str,
    on: Option<&str>,
) -> Result<()> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err(anyhow!("commit message is empty"));
    }
    let (ok_add, _, err_add) = run_git(client, &["add", "-A"], repo_root, on).await?;
    if !ok_add {
        return Err(anyhow!("git add failed: {}", err_add.trim()));
    }
    let (ok_cm, out_cm, err_cm) = run_git(client, &["commit", "-m", msg], repo_root, on).await?;
    if !ok_cm {
        let detail = if err_cm.trim().is_empty() {
            out_cm.trim()
        } else {
            err_cm.trim()
        };
        return Err(anyhow!("git commit failed: {detail}"));
    }
    Ok(())
}

/// List linked git worktrees for a repository.
pub async fn list_worktrees(
    client: &HerdrClient,
    repo_root: &str,
    on: Option<&str>,
) -> Result<Vec<WorktreeEntry>> {
    let (ok, out, _) = run_git(client, &["worktree", "list", "--porcelain"], repo_root, on).await?;
    if !ok {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for block in out.split("\n\n") {
        let mut path = None;
        let mut branch = None;
        let mut skip = false;
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                path = Some(normalize_path(p));
            } else if let Some(b) = line.strip_prefix("branch ") {
                branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
            } else if line == "bare" || line.starts_with("prunable") {
                skip = true;
            }
        }
        if !skip
            && let Some(p) = path
        {
            entries.push(WorktreeEntry {
                path: p,
                branch,
                is_main: entries.is_empty(),
            });
        }
    }
    Ok(entries)
}

/// Extract `owner/repo` from a GitHub HTTPS or SSH remote URL.
pub fn parse_github_repo(remote: &str) -> Option<String> {
    let trimmed = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let rest = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("git@github.com:"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com:22/"))?;
    let mut parts = rest.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

#[derive(Debug, Deserialize)]
struct GhPrRaw {
    number: u64,
    title: String,
    #[serde(rename = "isDraft", default)]
    is_draft: bool,
    #[serde(rename = "reviewDecision", default)]
    review_decision: Option<String>,
}

/// Load open GitHub PRs via `gh` on PATH (works cross-platform on Windows & Linux/macOS remotes).
pub async fn load_pull_requests(
    client: &HerdrClient,
    repo_root: &str,
    on: Option<&str>,
) -> PrListResult {
    let origin = match run_git(client, &["remote", "get-url", "origin"], repo_root, on).await {
        Ok((true, out, _)) => out,
        _ => {
            return PrListResult {
                state: PrLoadState::Unavailable("No git origin remote".into()),
                repo: None,
                items: Vec::new(),
            };
        }
    };
    let Some(repo) = parse_github_repo(&origin) else {
        return PrListResult {
            state: PrLoadState::Unavailable("Origin is not a GitHub repository".into()),
            repo: None,
            items: Vec::new(),
        };
    };

    let exec = client
        .machine_exec(
            &[
                "gh",
                "pr",
                "list",
                "--repo",
                &repo,
                "--state",
                "open",
                "--limit",
                "12",
                "--json",
                "number,title,isDraft,reviewDecision",
            ],
            Some(repo_root),
            on,
            Some(10.0),
        )
        .await;

    let res = match exec {
        Ok(r) if r.code == Some(0) => r,
        Ok(r) => {
            let msg = if r.stderr.trim().is_empty() {
                "GitHub CLI (`gh`) not signed in or unavailable".to_string()
            } else {
                r.stderr.lines().next().unwrap_or("gh failed").to_string()
            };
            return PrListResult {
                state: PrLoadState::Unavailable(msg),
                repo: Some(repo),
                items: Vec::new(),
            };
        }
        Err(_) => {
            return PrListResult {
                state: PrLoadState::Unavailable(
                    "GitHub CLI (`gh`) not installed on PATH".into(),
                ),
                repo: Some(repo),
                items: Vec::new(),
            };
        }
    };

    let parsed: Vec<GhPrRaw> = match serde_json::from_str(&res.stdout) {
        Ok(v) => v,
        Err(_) => {
            return PrListResult {
                state: PrLoadState::Unavailable("Unexpected response from `gh`".into()),
                repo: Some(repo),
                items: Vec::new(),
            };
        }
    };

    let mut items: Vec<PullRequest> = parsed
        .into_iter()
        .map(|pr| {
            let state = if pr.is_draft {
                PrReviewState::Draft
            } else {
                match pr.review_decision.as_deref() {
                    Some("CHANGES_REQUESTED") => PrReviewState::ChangesRequested,
                    Some("REVIEW_REQUIRED") => PrReviewState::AwaitingReview,
                    Some("APPROVED") => PrReviewState::Approved,
                    _ => PrReviewState::Open,
                }
            };
            PullRequest {
                number: pr.number,
                title: pr.title,
                url: format!("https://github.com/{repo}/pull/{}", pr.number),
                state,
                is_draft: pr.is_draft,
            }
        })
        .collect();
    items.sort_by(|a, b| {
        a.state
            .sort_rank()
            .cmp(&b.state.sort_rank())
            .then_with(|| b.number.cmp(&a.number))
    });

    PrListResult {
        state: PrLoadState::Ready,
        repo: Some(repo),
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_remotes() {
        assert_eq!(
            parse_github_repo("https://github.com/acme/shoal.git"),
            Some("acme/shoal".into())
        );
        assert_eq!(
            parse_github_repo("git@github.com:acme/shoal.git"),
            Some("acme/shoal".into())
        );
        assert_eq!(parse_github_repo("https://gitlab.com/acme/shoal.git"), None);
    }
}
