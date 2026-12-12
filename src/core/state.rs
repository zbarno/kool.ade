//! Loaded project state (SPECIFICATION.md §17 "Project State").
//!
//! This is the planner's single in-memory mirror of the durable artifacts.
//! Mutations happen only through `core::apply` after validation; the UI
//! reads this. Cloning is cheap (plain strings) and powers safe threading —
//! workers operate on snapshots, never on the UI's live instance.
//!
//! Seated operator (FR-13, D-14): the identity is derived from the connected
//! repository at every `load` (connect and each resync), with the tier order
//! verbatim from the approved specification: `user.name` preferred,
//! `user.email` fallback, the config's Current User block as tertiary
//! source, `(guest)` last resort. `effective_user()` always reflects that
//! derivation — the config block is a fallback override, not the primary
//! declaration.

use std::path::{Path, PathBuf};

use anyhow::anyhow;

use crate::artifacts::CONFIG_FILE;
#[cfg(test)]
use crate::artifacts::OPEN_ITEMS_FILE;
use crate::artifacts::config_io::{self, PlannerConfig};
use crate::artifacts::items_io;
use crate::artifacts::planning_store::PlanningStore;
use crate::artifacts::spec_doc;
use crate::domain::{OpenItem, ResolvedIdentity};

pub(crate) mod proposals;

/// Snapshot of one connected project.
#[derive(Debug, Clone)]
pub struct PlannerState {
    pub repo_root: PathBuf,
    /// Private installation-local operational root, separate from the code repository.
    pub planning_store: PlanningStore,
    /// Repository display name (directory name).
    pub title: String,
    /// Current specification Markdown, `None` before it existed.
    pub spec_text: Option<String>,
    /// Immutable published-document revision used by this state snapshot.
    pub published_spec_pin: Option<crate::core::published_specs::PublishedSpecPin>,
    pub(crate) published_feature_hashes: std::collections::BTreeMap<String, String>,
    /// The single current private proposal set, separate from published truth.
    pub local_spec_draft: Option<crate::core::apply::LocalSpecDraftV1>,
    pub active_feature: Option<(String, String)>,
    /// All feature deltas that have not reached Implemented or Abandoned.
    /// `active_feature` remains the current workflow focus for compatibility.
    pub active_features: Vec<(String, String)>,
    pub repositories: crate::core::project_repos::ProjectManifest,
    /// Local provider routes selected for this project's work categories.
    pub harness_routes: crate::persistence::project_harness_routes::ProjectHarnessRoutes,
    /// Open-item queue (sorted per `items_io::sort_queue`).
    pub items: Vec<OpenItem>,
    /// Completed planning items remain available on the board with their outcomes.
    pub resolved_items: Vec<OpenItem>,
    /// Local human identity configuration.
    pub config: PlannerConfig,
    /// Seated operator per FR-13 (git user.name → git user.email → config
    /// Current User block → `(guest)`), recomputed on every `load`/`resync`.
    pub identity: ResolvedIdentity,
    /// Serialized forms AT LOAD TIME — the write-diff baselines so a no-op
    /// turn never re-touches files.
    pub baseline_spec: Option<String>,
    pub baseline_items_md: String,
    pub baseline_planning_revision: String,
    pub workflow: crate::core::workflow::Workflow,
}

impl PlannerState {
    /// Read every artifact from disk into memory (strict: corrupt files are
    /// reported rather than guessed around — §16).
    #[cfg(test)]
    pub fn load(repo: &Path) -> anyhow::Result<Self> {
        let workspace_id = test_support::project_id_for_code_root(repo);
        test_support::seed_published_product_document(repo)?;
        let local_root = crate::persistence::project_dir(&workspace_id.hyphenated().to_string())
            .join("operational-state");
        let store = PlanningStore::for_code_repository(workspace_id, local_root, repo);
        Self::load_with_store(repo, &store)
    }

    /// Load planning artifacts from the injected store while keeping Git
    /// identity and code-workspace operations on `repo`.
    pub fn load_with_store(repo: &Path, store: &PlanningStore) -> anyhow::Result<Self> {
        store.with_consistent_read(|| Self::load_with_store_snapshot(repo, store))
    }

    fn load_with_store_snapshot(repo: &Path, store: &PlanningStore) -> anyhow::Result<Self> {
        let starting_revision = store.revision()?;
        let published = spec_doc::load_published(store)?;
        let mut loaded_store = store.clone();
        loaded_store.published_spec_pin = published.as_ref().map(|snapshot| snapshot.pin.clone());
        #[cfg(not(test))]
        anyhow::ensure!(
            loaded_store.published_repository_root.is_some(),
            "connect a code Git repository before opening a project"
        );
        #[cfg(test)]
        if loaded_store.published_repository_root.is_none() {
            crate::artifacts::product_docs::validate_change_metadata(&loaded_store)?;
        }
        #[cfg(test)]
        let local_draft = spec_doc::load_local(&loaded_store)?;
        #[cfg(not(test))]
        let local_draft = None;
        let spec = match published.as_ref() {
            Some(snapshot) => snapshot.markdown.clone(),
            None if loaded_store.published_repository_root.is_some() => None,
            None => local_draft,
        };
        let (items, resolved_items, _) = items_io::load_store_unlocked(&loaded_store)
            .map_err(|error| anyhow!("planning items are unreadable to the planner: {error}"))?;
        let baseline_items_md = items_io::serialize(&items);
        let config_text =
            match loaded_store.read(crate::artifacts::planning_store::paths::PROJECT_CONFIG) {
                Ok(bytes) => String::from_utf8(bytes)?,
                Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                    if source.kind() == std::io::ErrorKind::NotFound =>
                {
                    String::new()
                }
                Err(error) => return Err(error.into()),
            };
        let config = config_io::parse(&config_text)
            .map_err(|e| anyhow!("{CONFIG_FILE} failed to parse: {e}"))?;
        // FR-13: derive the seated operator from the connected repository's
        // git config, THEN the config block, THEN the guest. Probe failures
        // are None by design (§9: degraded but functional, never blocked).
        let git_name = crate::core::gitops::read_config(repo, "user.name");
        let git_email = crate::core::gitops::read_config(repo, "user.email");
        let identity = crate::domain::resolve_identity(
            git_name.as_deref(),
            git_email.as_deref(),
            config.user.as_ref(),
        );
        let fallback_title = repo
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project".into());
        let title = fallback_title;
        let workflow = crate::artifacts::task_docs::load_workflow_unlocked(&loaded_store)?;
        let local_spec_draft = crate::core::apply::load_current(&loaded_store)?;
        let published_features: crate::artifacts::product_docs::PublishedFeatures = match (
            loaded_store.published_repository_root.as_deref(),
            published.as_ref(),
        ) {
            (Some(code_root), Some(snapshot)) => {
                let reader =
                    crate::core::published_specs::PublishedSpecReader::for_primary_repository(
                        code_root,
                    )?;
                crate::artifacts::product_docs::published_features(&reader, &snapshot.pin)?
            }
            #[cfg(test)]
            (None, _) => crate::artifacts::product_docs::PublishedFeatures {
                active: crate::artifacts::product_docs::active_features(&loaded_store),
                ..Default::default()
            },
            _ => Default::default(),
        };
        let mut active_features = published_features.active;
        proposals::apply_local_feature_proposals(
            &mut active_features,
            local_spec_draft.as_ref(),
            loaded_store.published_spec_pin.as_ref(),
        )?;
        let active_feature = crate::artifacts::product_docs::active_feature_for_workflow_in(
            &active_features,
            &workflow,
        );
        let repositories = crate::core::project_repos::ProjectManifest::load(&loaded_store)?;
        let harness_routes =
            crate::persistence::project_harness_routes::ProjectHarnessRoutes::load(&loaded_store)?;
        let ending_revision = store.revision()?;
        anyhow::ensure!(
            starting_revision == ending_revision,
            "planning store changed while project state was loading (expected revision {starting_revision}, found {ending_revision})"
        );
        Ok(Self {
            repo_root: repo.to_path_buf(),
            planning_store: loaded_store,
            title,
            baseline_spec: spec.clone(),
            spec_text: spec,
            published_spec_pin: published.map(|snapshot| snapshot.pin),
            published_feature_hashes: published_features.content_hashes,
            local_spec_draft,
            active_feature,
            active_features,
            repositories,
            harness_routes,
            items,
            resolved_items,
            baseline_items_md,
            baseline_planning_revision: starting_revision,
            config,
            identity,
            workflow,
        })
    }

    /// Create only missing private operator settings. Published product
    /// documents are read from the code repository and are never bootstrapped
    /// into local operational state.
    pub fn bootstrap_missing(&mut self) -> anyhow::Result<Vec<String>> {
        let mut seeded_config = None;
        let mut changes = Vec::new();
        let config_missing = matches!(
            self.planning_store
                .read(crate::artifacts::planning_store::paths::PROJECT_CONFIG),
            Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound
        );
        if config_missing {
            let seeded = seed_initial_config(&self.config);
            changes.push((
                crate::artifacts::planning_store::paths::PROJECT_CONFIG.to_owned(),
                seeded.as_bytes().to_vec(),
            ));
            let re_parsed = config_io::parse(&seeded).map_err(|e| anyhow::anyhow!("{e}"))?;
            seeded_config = Some(re_parsed);
        }
        let (_, revision) = self
            .planning_store
            .transaction_with_revision(&changes, Some(&self.baseline_planning_revision))?;
        self.baseline_planning_revision = revision;
        if let Some(config) = seeded_config {
            self.config = config;
        }
        Ok(Vec::new())
    }

    /// Content-addressed comparison of an in-memory snapshot against a fresh
    /// disk read. Returns the names of the planning surfaces that drifted
    /// (empty = still safe to apply snapshot-based writes). Writers call this
    /// INSIDE the [`crate::core::writer_gate`] section, immediately before
    /// applying, so a stale snapshot is refused rather than allowed to
    /// clobber a rival writer's newer commit.
    pub fn drift_report(previous: &Self, current: &Self) -> Vec<&'static str> {
        let mut changed = Vec::new();
        if previous.spec_text != current.spec_text {
            changed.push("specification");
        }
        if previous.local_spec_draft != current.local_spec_draft {
            changed.push("local specification proposal");
        }
        if previous.items != current.items {
            changed.push("open items");
        }
        if previous.workflow != current.workflow {
            changed.push("workflow");
        }
        if previous.repositories != current.repositories {
            changed.push("repositories");
        }
        if previous.active_feature != current.active_feature {
            changed.push("active feature");
        }
        if previous.active_features != current.active_features {
            changed.push("active features");
        }
        if previous.resolved_items != current.resolved_items {
            changed.push("resolved items");
        }
        if previous.config != current.config {
            changed.push("configuration");
        }
        changed
    }

    /// Re-read artifacts from disk (e.g. user clicked Refresh after an
    /// external edit). Keeps baselines consistent with what is now on disk.
    pub fn resync(&mut self) -> anyhow::Result<()> {
        // A refresh is a new observation of the designated published ref.
        // Keep each already-built invocation pinned, while allowing an
        // explicit user refresh to resolve and pin the ref's current commit.
        let mut store = self.planning_store.clone();
        store.published_spec_pin = None;
        *self = Self::load_with_store(&self.repo_root, &store)?;
        Ok(())
    }

    pub fn planning_contract(&self) -> Option<&str> {
        self.active_feature
            .as_ref()
            .map(|(_, body)| body.as_str())
            .or(self.spec_text.as_deref())
    }

    /// Effective current user: the seated operator (FR-13 — git-derived at
    /// load; the config block only acts when git yields nothing), else a
    /// neutral guest that can still be served `General` questions.
    pub fn effective_user(&self) -> crate::domain::CurrentUser {
        self.identity.user.clone()
    }
}

mod mcp_config;
mod published_refresh;
#[cfg(test)]
pub(crate) mod test_support;

/// Serialize the optional local user identity.
fn seed_initial_config(existing: &PlannerConfig) -> String {
    config_io::serialize(existing)
}

#[cfg(test)]
mod tests;
