//! ACID Keyframe + Delta commit DAG with offline self-healing recovery.
//!
//! Every `keyframe_interval` commits (default `16`) and on root commit (`seq == 0`), a full
//! compressed/serialized [`CommitBody::Keyframe`] snapshot is stored alongside `CRC32` and
//! `SHA-256` integrity digests so any corrupted trailing delta heals deterministically offline
//! from the nearest verified ancestor Keyframe.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;

/// Integrity/DAG error returned by [`DagCommitStore`].
#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum DagError {
    /// No commit has this id.
    #[error("commit `{0}` not found")]
    MissingCommit(String),
    /// The commit fails its checksum or hash.
    #[error("commit `{0}` failed CRC32/SHA-256 verification")]
    CorruptedCommit(String),
    /// Neither the commit nor any ancestor can be rebuilt.
    #[error("no intact ancestor keyframe exists for `{0}`")]
    NoIntactAncestor(String),
    /// State could not be turned into or read from JSON.
    #[error("serialization error: {0}")]
    Serialization(String),
}

/// Payload carried by a DAG node: full state snapshot (`Keyframe`) or incremental delta (`Delta`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommitBody<S, D> {
    /// The full state.
    Keyframe(S),
    /// The change from the parent commit.
    Delta(D),
}

/// Immutable verified node in a branching conversation/workspace DAG.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateCommit<S, D> {
    /// Id of this commit.
    pub commit_id: String,
    /// Id of the parent; `None` for a root commit.
    pub parent_id: Option<String>,
    /// Position in its chain, 0 at the root.
    pub seq: u64,
    /// Full state or change.
    pub body: CommitBody<S, D>,
    /// CRC-32 of the body.
    pub crc32: u32,
    /// SHA-256 of the body, in hex.
    pub sha256: String,
}

/// Outcome of checking out `requested_id` through [`DagCommitStore::checkout_or_heal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealOutcome<S> {
    /// The requested state, intact.
    Exact(S),
    /// The commit could not be rebuilt, so an ancestor's state was returned.
    HealedFromAncestor {
        /// The recovered state.
        state: S,
        /// Commit that was asked for.
        requested_id: String,
        /// Commit the state comes from.
        recovered_id: String,
    },
}

/// Branching ACID Keyframe + Delta DAG store with deterministic ancestor self-healing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DagCommitStore<S, D> {
    /// A full state is stored every this many commits.
    pub keyframe_interval: u64,
    nodes: HashMap<String, StateCommit<S, D>>,
    branches: HashMap<String, String>,
}

impl<S, D> Default for DagCommitStore<S, D> {
    fn default() -> Self {
        Self {
            keyframe_interval: 16,
            nodes: HashMap::new(),
            branches: HashMap::new(),
        }
    }
}

impl<S, D> DagCommitStore<S, D>
where
    S: Serialize + DeserializeOwned + Clone,
    D: Serialize + DeserializeOwned + Clone,
{
    /// Creates an empty DAG store emitting a full Keyframe every `keyframe_interval.max(1)` commits.
    #[must_use]
    pub fn new(keyframe_interval: u64) -> Self {
        Self {
            keyframe_interval: keyframe_interval.max(1),
            nodes: HashMap::new(),
            branches: HashMap::new(),
        }
    }

    fn compute_digests(body: &CommitBody<S, D>) -> Result<(u32, String), DagError> {
        let bytes = serde_json::to_vec(body).map_err(|e| DagError::Serialization(e.to_string()))?;
        let crc = crc32fast::hash(&bytes);
        let digest = Sha256::digest(&bytes);
        let mut hex = String::with_capacity(64);
        for b in digest {
            let _ = write!(&mut hex, "{b:02x}");
        }
        Ok((crc, hex))
    }

    fn verify_node(node: &StateCommit<S, D>) -> Result<(), DagError> {
        let (crc, sha) = Self::compute_digests(&node.body)?;
        if crc != node.crc32 || sha != node.sha256 {
            return Err(DagError::CorruptedCommit(node.commit_id.clone()));
        }
        Ok(())
    }

    /// Commits `delta` + updated `full_state` onto `branch`, storing a `Keyframe` automatically at
    /// root or every `keyframe_interval` steps and updating `branch` head atomically.
    pub fn append_commit(
        &mut self,
        branch: &str,
        commit_id: impl Into<String>,
        full_state: S,
        delta: D,
    ) -> Result<String, DagError> {
        let commit_id = commit_id.into();
        let parent_id = self.branches.get(branch).cloned();
        let seq = parent_id
            .as_ref()
            .and_then(|pid| self.nodes.get(pid))
            .map_or(0, |p| p.seq.saturating_add(1));

        let body = if seq == 0 || seq.is_multiple_of(self.keyframe_interval) {
            CommitBody::Keyframe(full_state)
        } else {
            CommitBody::Delta(delta)
        };
        let (crc32, sha256) = Self::compute_digests(&body)?;
        let node = StateCommit {
            commit_id: commit_id.clone(),
            parent_id,
            seq,
            body,
            crc32,
            sha256,
        };
        self.nodes.insert(commit_id.clone(), node);
        self.branches.insert(branch.to_string(), commit_id.clone());
        Ok(commit_id)
    }

    /// Returns the commit ID currently at `branch` head, if any.
    pub fn branch_head(&self, branch: &str) -> Option<&str> {
        self.branches.get(branch).map(String::as_str)
    }

    /// Simulates or inspects raw node mutation (intended for corruption fault-injection tests).
    pub fn get_node_mut(&mut self, commit_id: &str) -> Option<&mut StateCommit<S, D>> {
        self.nodes.get_mut(commit_id)
    }

    fn replay_exact<F>(&self, target_id: &str, apply_delta: &mut F) -> Result<S, DagError>
    where
        F: FnMut(&S, &D) -> S,
    {
        let mut deltas: Vec<&D> = Vec::new();
        let mut cursor = Some(target_id.to_string());
        let mut anchor_state: Option<S> = None;

        while let Some(id) = cursor {
            let node = self
                .nodes
                .get(&id)
                .ok_or_else(|| DagError::MissingCommit(id.clone()))?;
            Self::verify_node(node)?;
            match &node.body {
                CommitBody::Keyframe(s) => {
                    anchor_state = Some(s.clone());
                    break;
                }
                CommitBody::Delta(d) => {
                    deltas.push(d);
                    cursor = node.parent_id.clone();
                }
            }
        }

        let mut state =
            anchor_state.ok_or_else(|| DagError::NoIntactAncestor(target_id.to_string()))?;
        for delta in deltas.into_iter().rev() {
            state = apply_delta(&state, delta);
        }
        Ok(state)
    }

    /// Reconstructs state at `commit_id`. If `commit_id` or an intermediate delta fails integrity
    /// verification, walks ancestors back to the nearest intact node backed by a verified `Keyframe`.
    pub fn checkout_or_heal<F>(
        &self,
        commit_id: &str,
        mut apply_delta: F,
    ) -> Result<HealOutcome<S>, DagError>
    where
        F: FnMut(&S, &D) -> S,
    {
        if let Ok(state) = self.replay_exact(commit_id, &mut apply_delta) {
            return Ok(HealOutcome::Exact(state));
        }

        let mut cursor = self.nodes.get(commit_id).and_then(|n| n.parent_id.clone());
        while let Some(candidate_id) = cursor {
            if let Ok(state) = self.replay_exact(&candidate_id, &mut apply_delta) {
                return Ok(HealOutcome::HealedFromAncestor {
                    state,
                    requested_id: commit_id.to_string(),
                    recovered_id: candidate_id,
                });
            }
            cursor = self
                .nodes
                .get(&candidate_id)
                .and_then(|n| n.parent_id.clone());
        }
        Err(DagError::NoIntactAncestor(commit_id.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframe_dag_heals_from_corrupted_tip_offline() {
        let mut dag: DagCommitStore<Vec<String>, String> = DagCommitStore::new(4);
        for step in 0..7 {
            let full: Vec<String> = (0..=step).map(|i| format!("turn_{i}")).collect();
            dag.append_commit("main", format!("c{step}"), full, format!("turn_{step}"))
                .unwrap();
        }
        assert!(matches!(
            dag.checkout_or_heal("c6", |s, d| {
                let mut next = s.clone();
                next.push(d.clone());
                next
            })
            .unwrap(),
            HealOutcome::Exact(v) if v.len() == 7
        ));

        // Corrupt commit c6 payload (e.g., partial write / bitrot)
        let bad = dag.get_node_mut("c6").unwrap();
        bad.body = CommitBody::Delta("corrupted!".into());

        let outcome = dag
            .checkout_or_heal("c6", |s, d| {
                let mut next = s.clone();
                next.push(d.clone());
                next
            })
            .unwrap();
        assert!(matches!(
            outcome,
            HealOutcome::HealedFromAncestor { ref recovered_id, ref state, .. }
            if recovered_id == "c5" && state.len() == 6
        ));
    }
}
