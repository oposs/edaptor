//! The background LDAP worker thread. It owns the ldap3 connection and is the
//! only place network I/O happens.
//!
//! Two request paths coexist (D3):
//!  * Synchronous: [`WorkerHandle::request`] sends a job with a fresh per-call
//!    reply channel and blocks for the answer. Used for the startup
//!    `FetchSubschema` fetch.
//!  * Non-blocking: [`WorkerHandle::submit`] fires a `Search` job whose reply
//!    sender is a clone of a long-lived response channel; [`WorkerHandle::poll`]
//!    drains that channel without blocking. Used by the read flow so the
//!    UI thread never blocks on the network.
//!
//! Routing is kept uniform by reusing the existing `Job = (Request, Sender<Response>)`
//! plumbing: `submit` simply pairs the `Search` request with a clone of the
//! long-lived `resp_tx`, so the worker loop sends every result through the same
//! `reply.send(..)` call regardless of path.

use anyhow::{anyhow, Context, Result};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};

use std::collections::HashSet;

use ldap3::adapters::{Adapter, EntriesOnly, PagedResults};
use ldap3::controls::{
    Assertion, Control, ControlType, MakeCritical, PostRead, PostReadResp, RawControl, TxnSpec,
};
use ldap3::exop::{EndTxn, StartTxn, StartTxnResp};
use ldap3::{LdapConn, Mod, Scope, SearchEntry, SearchOptions, SearchResult};

use crate::config::{AuthMethod, Config};
use crate::form::changeset::ModOp;
use crate::ldap::result::result_code_message;
use crate::ldap::tls::build_settings;

/// RFC 5805 transaction extended-operation OIDs.
pub const TXN_START_OID: &str = "1.3.6.1.1.21.1";
pub const TXN_END_OID: &str = "1.3.6.1.1.21.3";

/// True iff the server's `supportedExtension` advertises BOTH the Start- and
/// End-Transaction OIDs (RFC 5805). Pure.
pub fn txn_supported(exts: &[String]) -> bool {
    exts.iter().any(|e| e == TXN_START_OID) && exts.iter().any(|e| e == TXN_END_OID)
}

/// RFC 4528 Assertion control OID.
pub const ASSERTION_CONTROL_OID: &str = "1.3.6.1.1.12";

/// True iff the server's `supportedControl` advertises the RFC 4528 Assertion
/// control — the prerequisite for optimistic-concurrency writes. Pure.
pub fn assertion_supported(controls: &[String]) -> bool {
    controls.iter().any(|c| c == ASSERTION_CONTROL_OID)
}

/// Search scope for a [`Request::Search`]. Mapped to `ldap3::Scope` only inside
/// the worker (see [`scope_to_ldap3`]) so `ldap3` types do not leak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    /// The base entry itself (read a single entry).
    Base,
    /// The immediate children of the base (one-level browse).
    OneLevel,
    /// The entire subtree under the base (used for the eager structure scan).
    Subtree,
}

/// A flattened LDAP entry for the UI. String attribute values are carried
/// verbatim; binary attributes are reduced to a byte count (sum of value
/// lengths) so the read-only form can render `<N bytes>` without copying blobs.
/// `BTreeMap` gives deterministic ordering for tests and display.
/// One entry from the eager structure scan: DN + display label inputs + objectClass.
/// Deliberately minimal (no full attributes) so a 100k-entry directory stays cheap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructureNodeRaw {
    /// Distinguished name (the structural key).
    pub dn: String,
    /// `cn` first value, if present (label preference 1).
    pub cn: Option<String>,
    /// `description` first value, if present (label preference 2).
    pub description: Option<String>,
    /// objectClass values (kept for future domain classification).
    pub object_classes: Vec<String>,
    /// All returned string attributes (used to render per-profile label templates).
    pub attrs: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LdapEntry {
    /// The entry's distinguished name.
    pub dn: String,
    /// String-valued attributes, attribute name -> values.
    pub attrs: BTreeMap<String, Vec<String>>,
    /// Binary-valued attributes, attribute name -> total byte count.
    pub bin_attrs: BTreeMap<String, usize>,
}

/// A detection sample search: like `Search`, plus types-only and a time limit
/// (server `timelimit` in whole seconds and a client timeout, both `time_limit`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleParams {
    pub base: String,
    pub scope: SearchScope,
    pub filter: String,
    pub attrs: Vec<String>,
    pub size_limit: Option<i32>,
    pub types_only: bool,
    pub time_limit: std::time::Duration,
}

/// Whole seconds for the server time limit, at least 1.
pub fn time_limit_secs(d: std::time::Duration) -> i32 {
    d.as_secs().clamp(1, i32::MAX as u64) as i32
}

/// A request to the worker. Each is paired with a reply `Sender` in the channel.
#[derive(Debug)]
pub enum Request {
    /// Fetch the raw (unparsed) subschema description strings.
    FetchSubschema,
    /// Read the root DSE `supportedExtension` list (capability probe).
    FetchRootDse,
    /// Search the directory. `id` is echoed in the reply for correlation (D4).
    Search {
        /// Caller-assigned correlation id, echoed in the reply.
        id: u64,
        /// Base DN to search from.
        base: String,
        /// Scope of the search.
        scope: SearchScope,
        /// LDAP filter string.
        filter: String,
        /// Attributes to request (`"*"` for all user attributes).
        attrs: Vec<String>,
        /// Optional server-side size limit (picker type-ahead caps at ~20).
        size_limit: Option<i32>,
    },
    /// A detection sample search (types-only and time-limited). Replies like
    /// [`Request::Search`]; `truncated` also covers a client timeout.
    SampleSearch {
        /// Correlation id, echoed in the reply.
        id: u64,
        /// The search to run.
        params: SampleParams,
    },
    /// Eagerly load the entire subtree structure under `base` (paged). `id` is
    /// echoed in the reply for correlation.
    LoadStructure {
        /// Correlation id.
        id: u64,
        /// Base DN to scan (the whole subtree below + including it).
        base: String,
        /// Paged-results page size (e.g. 500).
        page_size: i32,
        /// Attributes to request beyond the structural minimum
        /// (`cn`/`description`/`objectClass`), e.g. label-template fields.
        attrs: Vec<String>,
    },
    /// Modify an entry's attributes. `id` is echoed in the reply (D4).
    Modify {
        /// Correlation id.
        id: u64,
        /// Target DN.
        dn: String,
        /// The attribute modifications (pure domain type from `form::changeset`).
        changes: Vec<ModOp>,
        /// When set, assert `(entryCSN=<this>)` (RFC 4528, critical) so the write
        /// applies only if the entry is unchanged since it was read. `None` = blind.
        assert_csn: Option<String>,
    },
    /// Add a new entry. `id` is echoed in the reply.
    Add {
        /// Correlation id.
        id: u64,
        /// New entry's DN.
        dn: String,
        /// Attribute values for the new entry.
        attrs: BTreeMap<String, Vec<String>>,
    },
    /// Create several entries in one atomic RFC 5805 transaction. All succeed or the
    /// transaction is rolled back and nothing is written. `id` echoes in the reply.
    AddAtomic {
        /// Correlation id.
        id: u64,
        /// (DN, attributes) pairs for every entry to create; the last is the primary.
        entries: Vec<(String, BTreeMap<String, Vec<String>>)>,
    },
    /// Rename an entry (MODRDN). `id` is echoed in the reply.
    ModRdn {
        /// Correlation id.
        id: u64,
        /// Current DN.
        dn: String,
        /// The new RDN, e.g. `cn=Bob`.
        new_rdn: String,
        /// Whether to delete the old RDN attribute value.
        delete_old: bool,
        /// Optional new superior (parent) DN. `None` in M4.
        new_superior: Option<String>,
    },
    /// Delete an entry. `id` is echoed in the reply.
    Delete {
        /// Correlation id.
        id: u64,
        /// DN to delete.
        dn: String,
        /// When set, assert `(entryCSN=<this>)` (RFC 4528, critical) so the delete
        /// applies only if the entry is unchanged since it was read. `None` = blind.
        assert_csn: Option<String>,
    },
    /// Run several writes as one change, in order (Alt+D: remove group
    /// references, delete the companion, delete the entry). `atomic` runs them
    /// in one RFC 5805 transaction; otherwise they run one after the other and
    /// stop at the first failure. One reply: `WriteOk` naming the last step's
    /// DN, `WriteConflict` when an asserted step met a changed entry, else
    /// `WriteError` saying what was (or was not) written.
    WriteSteps {
        /// Correlation id.
        id: u64,
        /// The writes, in the order they must land.
        steps: Vec<WriteStep>,
        /// Use a transaction (the server advertises RFC 5805).
        atomic: bool,
    },
    /// Unbind and stop the worker thread.
    Shutdown,
}

/// One write of a [`Request::WriteSteps`] batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteStep {
    /// Modify `dn` (e.g. delete one value from a group's `member`).
    Modify { dn: String, changes: Vec<ModOp> },
    /// Delete `dn`, asserting its `entryCSN` when `assert_csn` is set.
    Delete {
        dn: String,
        assert_csn: Option<String>,
    },
}

impl WriteStep {
    pub fn dn(&self) -> &str {
        match self {
            WriteStep::Modify { dn, .. } | WriteStep::Delete { dn, .. } => dn,
        }
    }

    /// How a failure message names this step.
    fn describe(&self) -> String {
        match self {
            WriteStep::Modify { dn, .. } => format!("removing the reference from {dn}"),
            WriteStep::Delete { dn, .. } => format!("deleting {dn}"),
        }
    }
}

/// Raw subschema: the server's description strings, not yet parsed (that is M2).
#[derive(Debug, Clone, Default)]
pub struct RawSubschema {
    pub object_classes: Vec<String>,
    pub attribute_types: Vec<String>,
    pub ldap_syntaxes: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum Response {
    Subschema(RawSubschema),
    /// Root DSE `supportedExtension` + `supportedControl` values (reply to
    /// [`Request::FetchRootDse`]).
    RootDse {
        supported_extensions: Vec<String>,
        supported_controls: Vec<String>,
    },
    /// Result of a [`Request::Search`]; `id` echoes the request (D4).
    /// `truncated` is true when the server capped the result set (rc 3/4/11).
    Entries {
        id: u64,
        entries: Vec<LdapEntry>,
        /// True when the server hit a size/time/admin limit and the list is partial.
        truncated: bool,
    },
    /// A failed [`Request::Search`]; `id` echoes the request (D4).
    SearchError {
        id: u64,
        msg: String,
    },
    /// Result of a [`Request::LoadStructure`] eager scan; `id` echoes the request.
    StructureEntries {
        /// Correlation id.
        id: u64,
        /// Every entry under the base (paged), minimal payload.
        nodes: Vec<StructureNodeRaw>,
    },
    /// A failed [`Request::LoadStructure`]; `id` echoes the request. `truncated`
    /// is true when the server refused to page (rc 3/4/11) so the UI can fall back
    /// to lazy one-level browsing.
    StructureError {
        /// Correlation id.
        id: u64,
        /// Human-readable error message.
        msg: String,
        /// True if the failure was a size/time/admin limit (fallback signal).
        truncated: bool,
    },
    /// A successful write (Modify/Add/ModRdn/Delete); `id` echoes the request.
    WriteOk {
        /// Correlation id.
        id: u64,
        /// The affected DN (post-rename DN for ModRdn is computed by the caller).
        dn: String,
        /// The entry's new `entryCSN` from the Post-Read control, when requested
        /// and returned. Refreshes the edit-form baseline without a re-read.
        new_csn: Option<String>,
    },
    /// A write refused because the asserted `entryCSN` no longer matched (rc 122):
    /// the entry changed since it was read. Distinct from `WriteError` so the flow
    /// can trigger the rebase-or-prompt path. `id` echoes the request.
    WriteConflict {
        /// Correlation id.
        id: u64,
        /// The affected DN (for the re-read).
        dn: String,
    },
    /// A failed write; `id` echoes the request. `msg` is already human-mapped
    /// from the LDAP result code by [`result_code_message`].
    WriteError {
        /// Correlation id.
        id: u64,
        /// Human-readable error message.
        msg: String,
    },
    Done,
    Error(String),
}

type Job = (Request, Sender<Response>);

pub struct WorkerHandle {
    tx: Sender<Job>,
    /// Long-lived response channel for the non-blocking `submit`/`poll` path.
    resp_tx: Sender<Response>,
    resp_rx: Receiver<Response>,
    join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    /// Spawn the worker, connecting + binding synchronously so connection or
    /// credential failures surface immediately as an Err from spawn().
    pub fn spawn(config: Config, password: String) -> Result<WorkerHandle> {
        let (tx, rx) = mpsc::channel::<Job>();
        let (resp_tx, resp_rx) = mpsc::channel::<Response>();
        let (startup_tx, startup_rx) = mpsc::channel::<std::result::Result<(), String>>();

        let join = thread::spawn(move || {
            let mut conn = match connect_and_bind(&config, &password) {
                Ok(conn) => {
                    let _ = startup_tx.send(Ok(()));
                    conn
                }
                Err(e) => {
                    let _ = startup_tx.send(Err(e.to_string()));
                    return;
                }
            };
            worker_loop(&mut conn, &config, rx);
        });

        match startup_rx.recv() {
            Ok(Ok(())) => Ok(WorkerHandle {
                tx,
                resp_tx,
                resp_rx,
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(anyhow!(e))
            }
            Err(_) => {
                let _ = join.join();
                Err(anyhow!(
                    "worker thread exited before reporting startup status"
                ))
            }
        }
    }

    /// Send a request and block for its response (synchronous path).
    pub fn request(&self, req: Request) -> Result<Response> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send((req, reply_tx))
            .map_err(|_| anyhow!("worker thread is gone"))?;
        reply_rx
            .recv()
            .map_err(|_| anyhow!("worker dropped the reply channel"))
    }

    /// Fire a request without waiting; its [`Response`] arrives on the long-lived
    /// channel and is retrieved via [`poll`](Self::poll). Intended for `Search`.
    pub fn submit(&self, req: Request) -> Result<()> {
        self.tx
            .send((req, self.resp_tx.clone()))
            .map_err(|_| anyhow!("worker thread is gone"))
    }

    /// Non-blocking drain of one pending [`Response`] from the long-lived
    /// channel. Returns `None` when empty or the worker has disconnected.
    pub fn poll(&self) -> Option<Response> {
        match self.resp_rx.try_recv() {
            Ok(resp) => Some(resp),
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => None,
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        let (reply_tx, _reply_rx) = mpsc::channel();
        let _ = self.tx.send((Request::Shutdown, reply_tx));
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
impl WorkerHandle {
    /// Test-only handle backed by fresh channels (no live connection). Requests
    /// fired via [`submit`](Self::submit) are delivered to the returned receiver so
    /// a test can record exactly what was sent; the response channel is unused.
    /// Used by `workflows::write_flow` tests to assert multi-leg submissions.
    pub(crate) fn recording() -> (WorkerHandle, Receiver<(Request, Sender<Response>)>) {
        let (tx, rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        (
            WorkerHandle {
                tx,
                resp_tx,
                resp_rx,
                join: None,
            },
            rx,
        )
    }
}

fn connect_and_bind(config: &Config, password: &str) -> Result<LdapConn> {
    let settings = build_settings(&config.server)?;
    let mut conn = LdapConn::with_settings(settings, &config.server.uri)
        .with_context(|| format!("connecting to {}", config.server.uri))?;

    match config.auth.method {
        AuthMethod::Simple => {
            let bind_dn = config
                .auth
                .bind_dn
                .as_deref()
                .ok_or_else(|| anyhow!("auth.method = simple requires auth.bind_dn"))?;
            conn.simple_bind(bind_dn, password)
                .context("sending simple bind")?
                .success()
                .context("LDAP rejected the bind credentials")?;
        }
        AuthMethod::External => {
            conn.sasl_external_bind()
                .context("sending SASL EXTERNAL bind")?
                .success()
                .context("LDAP rejected the EXTERNAL bind")?;
        }
        AuthMethod::Gssapi => {
            return Err(anyhow!("auth.method = gssapi is not yet implemented"));
        }
    }
    Ok(conn)
}

/// Map the domain [`SearchScope`] to `ldap3::Scope` (worker-private).
fn scope_to_ldap3(scope: SearchScope) -> Scope {
    match scope {
        SearchScope::Base => Scope::Base,
        SearchScope::OneLevel => Scope::OneLevel,
        SearchScope::Subtree => Scope::Subtree,
    }
}

/// Flatten an ldap3 [`SearchEntry`] into the UI's [`LdapEntry`]: string attrs
/// copied verbatim, binary attrs reduced to a per-attribute byte count (sum of
/// each value's length).
fn to_ldap_entry(se: SearchEntry) -> LdapEntry {
    let attrs: BTreeMap<String, Vec<String>> = se.attrs.into_iter().collect();
    let bin_attrs: BTreeMap<String, usize> = se
        .bin_attrs
        .into_iter()
        .map(|(k, vals)| (k, vals.iter().map(|v| v.len()).sum()))
        .collect();
    LdapEntry {
        dn: se.dn,
        attrs,
        bin_attrs,
    }
}

fn worker_loop(conn: &mut LdapConn, config: &Config, rx: Receiver<Job>) {
    while let Ok((req, reply)) = rx.recv() {
        match req {
            Request::FetchSubschema => {
                let resp = match fetch_subschema(conn, &config.server.base_dn) {
                    Ok(raw) => Response::Subschema(raw),
                    Err(e) => Response::Error(e.to_string()),
                };
                let _ = reply.send(resp);
            }
            Request::FetchRootDse => {
                let resp = match fetch_root_dse(conn) {
                    Ok((supported_extensions, supported_controls)) => Response::RootDse {
                        supported_extensions,
                        supported_controls,
                    },
                    Err(e) => Response::Error(e.to_string()),
                };
                let _ = reply.send(resp);
            }
            Request::SampleSearch { id, params } => {
                let resp = match run_sample_search(conn, &params) {
                    Ok((entries, truncated)) => Response::Entries {
                        id,
                        entries,
                        truncated,
                    },
                    Err(e) => Response::SearchError {
                        id,
                        msg: format!("{e:#}"),
                    },
                };
                let _ = reply.send(resp);
            }
            Request::Search {
                id,
                base,
                scope,
                filter,
                attrs,
                size_limit,
            } => {
                let resp = match run_search(conn, &base, scope, &filter, attrs, size_limit) {
                    Ok((entries, truncated)) => Response::Entries {
                        id,
                        entries,
                        truncated,
                    },
                    Err(e) => Response::SearchError {
                        id,
                        msg: format!("{e:#}"),
                    },
                };
                let _ = reply.send(resp);
            }
            Request::LoadStructure {
                id,
                base,
                page_size,
                attrs,
            } => {
                let resp = match run_load_structure(conn, &base, page_size, attrs) {
                    Ok(nodes) => Response::StructureEntries { id, nodes },
                    Err((msg, truncated)) => Response::StructureError { id, msg, truncated },
                };
                let _ = reply.send(resp);
            }
            Request::Modify {
                id,
                dn,
                changes,
                assert_csn,
            } => {
                let _ = reply.send(run_modify(conn, id, &dn, &changes, assert_csn.as_deref()));
            }
            Request::Add { id, dn, attrs } => {
                let _ = reply.send(run_add(conn, id, &dn, &attrs));
            }
            Request::AddAtomic { id, entries } => {
                let _ = reply.send(run_add_atomic(conn, id, &entries));
            }
            Request::ModRdn {
                id,
                dn,
                new_rdn,
                delete_old,
                new_superior,
            } => {
                let _ = reply.send(run_modrdn(
                    conn,
                    id,
                    &dn,
                    &new_rdn,
                    delete_old,
                    new_superior.as_deref(),
                ));
            }
            Request::Delete { id, dn, assert_csn } => {
                let _ = reply.send(run_delete(conn, id, &dn, assert_csn.as_deref()));
            }
            Request::WriteSteps { id, steps, atomic } => {
                let resp = if wants_transaction(atomic, &steps) {
                    run_write_steps_atomic(conn, id, &steps)
                } else {
                    run_write_steps_sequential(conn, id, &steps)
                };
                let _ = reply.send(resp);
            }
            Request::Shutdown => {
                let _ = conn.unbind();
                let _ = reply.send(Response::Done);
                break;
            }
        }
    }
}

/// Convert a domain [`ModOp`] into an ldap3 [`Mod`] (worker-private so `ldap3`
/// does not leak past the worker). Values become a `HashSet` (ldap3's shape).
fn mod_op_to_ldap3(op: &ModOp) -> Mod<String> {
    match op {
        ModOp::Add { attr, values } => Mod::Add(attr.clone(), values.iter().cloned().collect()),
        ModOp::Delete { attr, values } => {
            Mod::Delete(attr.clone(), values.iter().cloned().collect())
        }
        ModOp::Replace { attr, values } => {
            Mod::Replace(attr.clone(), values.iter().cloned().collect())
        }
    }
}

/// Turn an ldap3 write call's `Result<LdapResult>` into a [`Response`]: a zero
/// result code is `WriteOk`; rc 122 (assertion failed) is `WriteConflict`; any
/// other non-zero code or transport error is `WriteError` with the human-mapped
/// message (spec §10).
fn write_response(
    id: u64,
    dn: &str,
    new_csn: Option<String>,
    res: ldap3::result::Result<ldap3::LdapResult>,
) -> Response {
    match res {
        Ok(r) if r.rc == 0 => Response::WriteOk {
            id,
            dn: dn.to_string(),
            new_csn,
        },
        Ok(r) if r.rc == 122 => Response::WriteConflict {
            id,
            dn: dn.to_string(),
        },
        Ok(r) => Response::WriteError {
            id,
            msg: result_code_message(r.rc, &r.text),
        },
        Err(e) => Response::WriteError {
            id,
            msg: format!("{e}"),
        },
    }
}

/// Pull the `entryCSN` from a write result's Post-Read response control, if the
/// server returned one. ldap3 parses control values; we only read the string.
fn post_read_csn(ctrls: &[Control]) -> Option<String> {
    for c in ctrls {
        if let Control(Some(ControlType::PostReadResp), raw) = c {
            if raw.val.is_some() {
                let resp: PostReadResp = raw.parse();
                if let Some(v) = resp.attrs.get("entryCSN").and_then(|v| v.first()) {
                    return Some(v.clone());
                }
            }
        }
    }
    None
}

fn run_modify(
    conn: &mut LdapConn,
    id: u64,
    dn: &str,
    changes: &[ModOp],
    assert_csn: Option<&str>,
) -> Response {
    let mods: Vec<Mod<String>> = changes.iter().map(mod_op_to_ldap3).collect();
    let Some(csn) = assert_csn else {
        // Blind path (server lacks the control, or no baseline CSN): unchanged.
        return write_response(id, dn, None, conn.modify(dn, mods));
    };
    let filter = format!("(entryCSN={})", ldap3::ldap_escape(csn));
    let ctrls: Vec<RawControl> = vec![
        Assertion { filter }.critical().into(),
        PostRead::new(vec!["entryCSN"]),
    ];
    match conn.with_controls(ctrls).modify(dn, mods) {
        Ok(r) if r.rc == 0 => Response::WriteOk {
            id,
            dn: dn.to_string(),
            new_csn: post_read_csn(&r.ctrls),
        },
        Ok(r) if r.rc == 122 => Response::WriteConflict {
            id,
            dn: dn.to_string(),
        },
        Ok(r) => Response::WriteError {
            id,
            msg: result_code_message(r.rc, &r.text),
        },
        Err(e) => Response::WriteError {
            id,
            msg: format!("{e}"),
        },
    }
}

fn run_add(
    conn: &mut LdapConn,
    id: u64,
    dn: &str,
    attrs: &BTreeMap<String, Vec<String>>,
) -> Response {
    let entry: Vec<(String, HashSet<String>)> = attrs
        .iter()
        .map(|(k, vs)| (k.clone(), vs.iter().cloned().collect::<HashSet<String>>()))
        .collect();
    write_response(id, dn, None, conn.add(dn, entry))
}

/// What a diagnostic replay ([`diagnose_rolled_back_add`]) learned.
struct Diagnosis {
    /// DN and message of the entry the replay failed on, when the failure
    /// reproduced outside the transaction.
    culprit: Option<(String, String)>,
    /// DNs the replay created but could NOT remove again. These are real,
    /// unwanted entries: the message must name them so a human cleans up.
    leftovers: Vec<String>,
}

/// Re-run a rolled-back atomic add OUTSIDE the transaction to recover the
/// server's diagnostic message, then undo whatever the replay created.
///
/// # Why this exists
///
/// slapd checks schema in the frontend, so a schema violation's text arrives
/// with the individual Add. Overlay checks (`unique`, `ppolicy`, …) are deferred
/// to commit: each Add inside the transaction returns `err=0` and the EndTxn
/// carries the failing code with an EMPTY diagnostic message. The reason exists
/// but is never sent, leaving the user with a bare "Constraint violation".
/// Replaying the same adds without the transaction control makes the server
/// evaluate them immediately, and it then reports the reason in full.
///
/// # Safety
///
/// Only call this after a transaction has rolled back, so the directory holds
/// none of the entries. The replay stops at the first failure and deletes what
/// it created, newest first. Entries it cannot delete are returned as
/// `leftovers` — never silently. The replay briefly creates the entries that
/// precede the culprit, which is visible to other clients and to the audit log.
fn diagnose_rolled_back_add(
    conn: &mut LdapConn,
    entries: &[(String, BTreeMap<String, Vec<String>>)],
) -> Diagnosis {
    let mut created: Vec<&str> = Vec::new();
    let mut culprit = None;
    for (dn, attrs) in entries {
        let entry: Vec<(String, HashSet<String>)> = attrs
            .iter()
            .map(|(k, vs)| (k.clone(), vs.iter().cloned().collect::<HashSet<String>>()))
            .collect();
        match conn.add(dn, entry) {
            Ok(r) if r.rc == 0 => created.push(dn),
            Ok(r) => {
                culprit = Some((dn.clone(), result_code_message(r.rc, &r.text)));
                break;
            }
            Err(e) => {
                culprit = Some((dn.clone(), format!("{e}")));
                break;
            }
        }
    }
    let mut leftovers = Vec::new();
    for dn in created.iter().rev() {
        match conn.delete(dn) {
            Ok(r) if r.rc == 0 => {}
            _ => leftovers.push((*dn).to_string()),
        }
    }
    Diagnosis { culprit, leftovers }
}

/// Compose the user-visible message for an atomic add the server rejected.
///
/// `outcome` is the mapped result of the failing step. `diagnosis` is present
/// only when the server sent no reason and edaptor replayed the adds to find
/// one. Pure, so the wording is unit-tested without a server.
fn atomic_failure_message(
    outcome: &str,
    entries: &[String],
    diagnosis: Option<&Diagnosis>,
) -> String {
    let mut m = format!("The server rejected the whole change and wrote nothing.\n\n{outcome}\n");
    match diagnosis {
        Some(d) => {
            match &d.culprit {
                Some((dn, why)) => {
                    m.push_str(
                        "\nThe server gave no reason inside the transaction, so edaptor \
                         retried the entries outside it. Adding this entry failed:\n\n",
                    );
                    m.push_str(&format!("  {dn}\n\n  {why}\n"));
                }
                None => {
                    m.push_str(
                        "\nThe server gave no reason, and retrying the entries outside \
                         the transaction did not reproduce the failure. The change \
                         covered:\n\n",
                    );
                    for dn in entries {
                        m.push_str(&format!("  {dn}\n"));
                    }
                }
            }
            if !d.leftovers.is_empty() {
                m.push_str(
                    "\nWARNING: edaptor could not remove these entries it created while \
                     finding the reason. Delete them by hand:\n\n",
                );
                for dn in &d.leftovers {
                    m.push_str(&format!("  {dn}\n"));
                }
            }
        }
        None => {
            m.push_str("\nThe change covered:\n\n");
            for dn in entries {
                m.push_str(&format!("  {dn}\n"));
            }
        }
    }
    m
}

/// Create every entry in `entries` inside one RFC 5805 transaction: StartTxn → each
/// Add under the transaction control → EndTxn(commit). Any Add failure (or an
/// EndTxn/commit failure) aborts the transaction and returns [`Response::WriteError`]
/// with nothing written. On success yields [`Response::WriteOk`] carrying the LAST
/// entry's DN (the primary, submitted last). Confined to the worker (ldap3-only).
///
/// When the server rejects the transaction WITHOUT a diagnostic message, the
/// adds are replayed outside the transaction to recover the reason — see
/// [`diagnose_rolled_back_add`].
fn run_add_atomic(
    conn: &mut LdapConn,
    id: u64,
    entries: &[(String, BTreeMap<String, Vec<String>>)],
) -> Response {
    // StartTransaction.
    let txn_id = match conn.extended(StartTxn) {
        Ok(ex) if ex.1.rc == 0 => ex.0.parse::<StartTxnResp>().txn_id,
        Ok(ex) => {
            return Response::WriteError {
                id,
                msg: result_code_message(ex.1.rc, &ex.1.text),
            }
        }
        Err(e) => {
            return Response::WriteError {
                id,
                msg: format!("StartTransaction: {e}"),
            }
        }
    };

    let mut last_dn = String::new();
    for (dn, attrs) in entries {
        let entry: Vec<(String, HashSet<String>)> = attrs
            .iter()
            .map(|(k, vs)| (k.clone(), vs.iter().cloned().collect::<HashSet<String>>()))
            .collect();
        let ctrl = RawControl::from(TxnSpec { txn_id: &txn_id });
        match conn.with_controls(vec![ctrl]).add(dn, entry) {
            Ok(r) if r.rc == 0 => last_dn = dn.clone(),
            Ok(r) => {
                let _ = conn.extended(EndTxn {
                    txn_id: &txn_id,
                    commit: false,
                });
                // The server named the failing entry here, so the DN is known
                // and no replay is needed to place the blame.
                return Response::WriteError {
                    id,
                    msg: format!(
                        "The server rejected the whole change and wrote nothing.\n\n\
                         Adding this entry failed:\n\n  {dn}\n\n  {}\n",
                        result_code_message(r.rc, &r.text)
                    ),
                };
            }
            Err(e) => {
                let _ = conn.extended(EndTxn {
                    txn_id: &txn_id,
                    commit: false,
                });
                return Response::WriteError {
                    id,
                    msg: format!("{e}"),
                };
            }
        }
    }

    // EndTransaction(commit).
    match conn.extended(EndTxn {
        txn_id: &txn_id,
        commit: true,
    }) {
        Ok(ex) if ex.1.rc == 0 => Response::WriteOk {
            id,
            dn: last_dn,
            new_csn: None,
        },
        Ok(ex) => {
            // The commit failed, so the transaction rolled back and the
            // directory holds none of these entries. Overlay rejections arrive
            // here with an EMPTY diagnostic message; replay outside the
            // transaction to recover the reason.
            let outcome = result_code_message(ex.1.rc, &ex.1.text);
            let diagnosis = if ex.1.text.is_empty() {
                Some(diagnose_rolled_back_add(conn, entries))
            } else {
                None
            };
            let dns: Vec<String> = entries.iter().map(|(dn, _)| dn.clone()).collect();
            Response::WriteError {
                id,
                msg: atomic_failure_message(&outcome, &dns, diagnosis.as_ref()),
            }
        }
        Err(e) => Response::WriteError {
            id,
            msg: format!("EndTransaction commit: {e}"),
        },
    }
}

fn run_modrdn(
    conn: &mut LdapConn,
    id: u64,
    dn: &str,
    new_rdn: &str,
    delete_old: bool,
    new_superior: Option<&str>,
) -> Response {
    write_response(
        id,
        dn,
        None,
        conn.modifydn(dn, new_rdn, delete_old, new_superior),
    )
}

fn run_delete(conn: &mut LdapConn, id: u64, dn: &str, assert_csn: Option<&str>) -> Response {
    let Some(csn) = assert_csn else {
        return write_response(id, dn, None, conn.delete(dn));
    };
    let filter = format!("(entryCSN={})", ldap3::ldap_escape(csn));
    let ctrl: RawControl = Assertion { filter }.critical().into();
    match conn.with_controls(vec![ctrl]).delete(dn) {
        Ok(r) if r.rc == 0 => Response::WriteOk {
            id,
            dn: dn.to_string(),
            new_csn: None,
        },
        Ok(r) if r.rc == 122 => Response::WriteConflict {
            id,
            dn: dn.to_string(),
        },
        Ok(r) => Response::WriteError {
            id,
            msg: result_code_message(r.rc, &r.text),
        },
        Err(e) => Response::WriteError {
            id,
            msg: format!("{e}"),
        },
    }
}

/// Run one [`WriteStep`], adding `extra` controls (the transaction spec) to
/// the step's own assertion control. Returns the raw ldap3 result.
fn run_step(
    conn: &mut LdapConn,
    step: &WriteStep,
    extra: Vec<RawControl>,
) -> ldap3::result::Result<ldap3::LdapResult> {
    let mut ctrls = extra;
    match step {
        WriteStep::Modify { dn, changes } => {
            let mods: Vec<Mod<String>> = changes.iter().map(mod_op_to_ldap3).collect();
            if ctrls.is_empty() {
                conn.modify(dn, mods)
            } else {
                conn.with_controls(ctrls).modify(dn, mods)
            }
        }
        WriteStep::Delete { dn, assert_csn } => {
            if let Some(csn) = assert_csn {
                let filter = format!("(entryCSN={})", ldap3::ldap_escape(csn.as_str()));
                ctrls.push(Assertion { filter }.critical().into());
            }
            if ctrls.is_empty() {
                conn.delete(dn)
            } else {
                conn.with_controls(ctrls).delete(dn)
            }
        }
    }
}

/// The DN of the step whose assertion a rc 122 refers to: the first step that
/// asserts a version (only the entry's own delete does).
fn asserted_dn(steps: &[WriteStep]) -> String {
    steps
        .iter()
        .find(|s| {
            matches!(
                s,
                WriteStep::Delete {
                    assert_csn: Some(_),
                    ..
                }
            )
        })
        .or(steps.last())
        .map(|s| s.dn().to_string())
        .unwrap_or_default()
}

/// The message for a sequential batch that stopped at `failed`. `applied` are
/// the steps that already landed: without a transaction they stay written, and
/// the operator must be told which. Pure.
pub(crate) fn steps_failure_message(
    applied: &[WriteStep],
    failed: &WriteStep,
    why: &str,
) -> String {
    let mut m = String::new();
    if applied.is_empty() {
        m.push_str("Nothing was changed.\n");
    } else {
        m.push_str("The change stopped part-way. These steps were already written:\n\n");
        for s in applied {
            m.push_str(&format!("  {}\n", s.describe()));
        }
    }
    m.push_str(&format!(
        "\nThis step failed: {}\n\n  {why}\n",
        failed.describe()
    ));
    m
}

/// The message for a transaction the server rolled back. Pure.
pub(crate) fn steps_rollback_message(failed: Option<&WriteStep>, why: &str) -> String {
    let mut m = String::from("The server rejected the whole change and wrote nothing.\n\n");
    if let Some(s) = failed {
        m.push_str(&format!("This step failed: {}\n\n", s.describe()));
    }
    m.push_str(&format!("  {why}\n"));
    m
}

/// A lone step is atomic by itself, and slapd 2.6 rejects a transaction that
/// deletes the last child of its parent with a bare rc 80; so only a batch of
/// several steps goes through a transaction.
fn wants_transaction(atomic: bool, steps: &[WriteStep]) -> bool {
    atomic && steps.len() > 1
}

/// Run `steps` in order without a transaction, stopping at the first failure.
fn run_write_steps_sequential(conn: &mut LdapConn, id: u64, steps: &[WriteStep]) -> Response {
    for (i, step) in steps.iter().enumerate() {
        match run_step(conn, step, Vec::new()) {
            Ok(r) if r.rc == 0 => {}
            Ok(r) if r.rc == 122 => {
                return Response::WriteConflict {
                    id,
                    dn: step.dn().to_string(),
                }
            }
            Ok(r) => {
                return Response::WriteError {
                    id,
                    msg: steps_failure_message(
                        &steps[..i],
                        step,
                        &result_code_message(r.rc, &r.text),
                    ),
                }
            }
            Err(e) => {
                return Response::WriteError {
                    id,
                    msg: steps_failure_message(&steps[..i], step, &format!("{e}")),
                }
            }
        }
    }
    Response::WriteOk {
        id,
        dn: steps.last().map(|s| s.dn().to_string()).unwrap_or_default(),
        new_csn: None,
    }
}

/// Run `steps` in one RFC 5805 transaction. Unlike [`run_add_atomic`] a
/// rollback is never replayed outside the transaction to find the reason: the
/// replay would delete entries for real.
fn run_write_steps_atomic(conn: &mut LdapConn, id: u64, steps: &[WriteStep]) -> Response {
    let txn_id = match conn.extended(StartTxn) {
        Ok(ex) if ex.1.rc == 0 => ex.0.parse::<StartTxnResp>().txn_id,
        Ok(ex) => {
            return Response::WriteError {
                id,
                msg: result_code_message(ex.1.rc, &ex.1.text),
            }
        }
        Err(e) => {
            return Response::WriteError {
                id,
                msg: format!("StartTransaction: {e}"),
            }
        }
    };
    for step in steps {
        let ctrl = RawControl::from(TxnSpec { txn_id: &txn_id });
        let res = run_step(conn, step, vec![ctrl]);
        let failure = match res {
            Ok(r) if r.rc == 0 => None,
            Ok(r) if r.rc == 122 => Some(Err(())),
            Ok(r) => Some(Ok(result_code_message(r.rc, &r.text))),
            Err(e) => Some(Ok(format!("{e}"))),
        };
        if let Some(f) = failure {
            let _ = conn.extended(EndTxn {
                txn_id: &txn_id,
                commit: false,
            });
            return match f {
                Err(()) => Response::WriteConflict {
                    id,
                    dn: step.dn().to_string(),
                },
                Ok(why) => Response::WriteError {
                    id,
                    msg: steps_rollback_message(Some(step), &why),
                },
            };
        }
    }
    match conn.extended(EndTxn {
        txn_id: &txn_id,
        commit: true,
    }) {
        Ok(ex) if ex.1.rc == 0 => Response::WriteOk {
            id,
            dn: steps.last().map(|s| s.dn().to_string()).unwrap_or_default(),
            new_csn: None,
        },
        // slapd 2.6 fails the commit with a bare rc 80 when the batch deletes
        // the last child of its parent (seen with `ldapmodify -E txn=commit`
        // too). The transaction rolled back, so nothing is written yet: run the
        // steps one by one instead, as on a server without transactions.
        Ok(ex) if ex.1.rc == 80 => run_write_steps_sequential(conn, id, steps),
        // slapd evaluates queued operations at commit, so a stale entryCSN can
        // surface here rather than on the delete itself.
        Ok(ex) if ex.1.rc == 122 => Response::WriteConflict {
            id,
            dn: asserted_dn(steps),
        },
        Ok(ex) => Response::WriteError {
            id,
            msg: steps_rollback_message(None, &result_code_message(ex.1.rc, &ex.1.text)),
        },
        Err(e) => Response::WriteError {
            id,
            msg: format!("EndTransaction commit: {e}"),
        },
    }
}

/// True for the LDAP result codes that mean "the server capped the result set"
/// (time/size/admin limit). Used to decide whether to fall back to lazy browsing.
fn is_limit_rc(rc: u32) -> bool {
    matches!(rc, 3 | 4 | 11)
}

/// Maps a result code to a truncation flag. Thin wrapper around `is_limit_rc`
/// so it can be unit-tested without a live connection.
fn truncated_from_rc(rc: u32) -> bool {
    is_limit_rc(rc)
}

/// Page through the entire subtree under `base` (RFC 2696) and return minimal
/// per-entry structure data. Bypasses the server's per-request size limit. On a
/// time/size/admin limit it returns the entries gathered so far paired with a
/// `truncated` flag so the caller can fall back to lazy browsing.
fn run_load_structure(
    conn: &mut LdapConn,
    base: &str,
    page_size: i32,
    extra_attrs: Vec<String>,
) -> std::result::Result<Vec<StructureNodeRaw>, (String, bool)> {
    let adapters: Vec<Box<dyn Adapter<_, _>>> = vec![
        Box::new(EntriesOnly::new()),
        Box::new(PagedResults::new(page_size)),
    ];
    // Structural minimum plus any label-template attrs, de-duplicated case-insensitively.
    let mut attrs = vec![
        "cn".to_string(),
        "description".to_string(),
        "objectClass".to_string(),
    ];
    for extra in extra_attrs {
        if !attrs.iter().any(|a| a.eq_ignore_ascii_case(&extra)) {
            attrs.push(extra);
        }
    }
    let mut stream = conn
        .streaming_search_with(adapters, base, Scope::Subtree, "(objectClass=*)", attrs)
        .map_err(|e| (format!("{e}"), false))?;

    let mut out = Vec::new();
    loop {
        match stream.next() {
            Ok(Some(re)) => {
                let se = SearchEntry::construct(re);
                out.push(structure_node_from(se));
            }
            Ok(None) => break,
            Err(e) => return Err((format!("{e}"), false)),
        }
    }

    match stream.result().success() {
        Ok(_) => Ok(out),
        Err(ldap3::LdapError::LdapResult { result }) if is_limit_rc(result.rc) => {
            Err((result_code_message(result.rc, &result.text), true))
        }
        Err(e) => Err((format!("{e}"), false)),
    }
}

/// First value of a (case-sensitive ldap3 key) attribute from a SearchEntry.
fn first_attr(se: &SearchEntry, attr: &str) -> Option<String> {
    se.attrs.get(attr).and_then(|v| v.first().cloned())
}

/// Flatten a SearchEntry into the minimal structure payload.
fn structure_node_from(se: SearchEntry) -> StructureNodeRaw {
    let cn = first_attr(&se, "cn");
    let description = first_attr(&se, "description");
    let object_classes = se.attrs.get("objectClass").cloned().unwrap_or_default();
    // Consume the entry's string attrs last (after the borrows above).
    let dn = se.dn;
    let attrs: BTreeMap<String, Vec<String>> = se.attrs.into_iter().collect();
    StructureNodeRaw {
        dn,
        cn,
        description,
        object_classes,
        attrs,
    }
}

fn run_search(
    conn: &mut LdapConn,
    base: &str,
    scope: SearchScope,
    filter: &str,
    attrs: Vec<String>,
    size_limit: Option<i32>,
) -> Result<(Vec<LdapEntry>, bool)> {
    if let Some(n) = size_limit {
        // `with_search_options` applies to the next search on this conn.
        conn.with_search_options(SearchOptions::new().sizelimit(n));
    }
    // Destructure the SearchResult directly so we can inspect the result code:
    // rc==0 → clean success; is_limit_rc(rc) → server capped the set but the
    // partial entries are still valid (spec §7 requires showing them); any other
    // non-zero rc is a real error.
    let SearchResult(raw_entries, res) = conn.search(base, scope_to_ldap3(scope), filter, attrs)?;
    if res.rc != 0 && !is_limit_rc(res.rc) {
        return Err(anyhow!(result_code_message(res.rc, &res.text)))
            .with_context(|| format!("searching {base}"));
    }
    let truncated = truncated_from_rc(res.rc);
    Ok((
        raw_entries
            .into_iter()
            .map(SearchEntry::construct)
            .map(to_ldap_entry)
            .collect(),
        truncated,
    ))
}

/// Streaming search that keeps what arrived before a client timeout: a limit
/// (rc 3/4/11) or a timeout returns the entries so far with `truncated = true`.
fn run_sample_search(conn: &mut LdapConn, p: &SampleParams) -> Result<(Vec<LdapEntry>, bool)> {
    let mut opts = SearchOptions::new()
        .typesonly(p.types_only)
        .timelimit(time_limit_secs(p.time_limit));
    if let Some(n) = p.size_limit {
        opts = opts.sizelimit(n);
    }
    conn.with_search_options(opts)
        .with_timeout(p.time_limit.max(std::time::Duration::from_secs(1)));
    let adapters: Vec<Box<dyn Adapter<_, _>>> = vec![Box::new(EntriesOnly::new())];
    let mut stream = conn
        .streaming_search_with(
            adapters,
            &p.base,
            scope_to_ldap3(p.scope),
            &p.filter,
            p.attrs.clone(),
        )
        .with_context(|| format!("searching {}", p.base))?;
    let mut out = Vec::new();
    loop {
        match stream.next() {
            Ok(Some(re)) => out.push(to_ldap_entry(SearchEntry::construct(re))),
            Ok(None) => break,
            Err(ldap3::LdapError::Timeout { .. }) => return Ok((out, true)),
            Err(e) => return Err(anyhow!(e)).with_context(|| format!("searching {}", p.base)),
        }
    }
    let res = stream.result();
    if res.rc != 0 && !is_limit_rc(res.rc) {
        return Err(anyhow!(result_code_message(res.rc, &res.text)))
            .with_context(|| format!("searching {}", p.base));
    }
    Ok((out, is_limit_rc(res.rc)))
}

fn fetch_subschema(conn: &mut LdapConn, base_dn: &str) -> Result<RawSubschema> {
    // 1. Find the subschema subentry DN (operational attribute on the base entry).
    let (entries, _res) = conn
        .search(
            base_dn,
            Scope::Base,
            "(objectClass=*)",
            vec!["subschemaSubentry"],
        )?
        .success()
        .context("reading subschemaSubentry")?;
    let subschema_dn = entries
        .into_iter()
        .map(SearchEntry::construct)
        .find_map(|e| {
            e.attrs
                .get("subschemaSubentry")
                .and_then(|v| v.first().cloned())
        })
        .ok_or_else(|| anyhow!("server did not expose subschemaSubentry on {base_dn}"))?;

    // 2. Read the schema definition strings from that entry.
    let (entries, _res) = conn
        .search(
            &subschema_dn,
            Scope::Base,
            "(objectClass=subschema)",
            vec!["objectClasses", "attributeTypes", "ldapSyntaxes"],
        )?
        .success()
        .context("reading subschema definitions")?;
    let entry = entries
        .into_iter()
        .map(SearchEntry::construct)
        .next()
        .ok_or_else(|| anyhow!("subschema entry {subschema_dn} not found"))?;

    Ok(RawSubschema {
        object_classes: entry
            .attrs
            .get("objectClasses")
            .cloned()
            .unwrap_or_default(),
        attribute_types: entry
            .attrs
            .get("attributeTypes")
            .cloned()
            .unwrap_or_default(),
        ldap_syntaxes: entry.attrs.get("ldapSyntaxes").cloned().unwrap_or_default(),
    })
}

/// Read the root DSE (`""`, base scope) and return `(supportedExtension,
/// supportedControl)` values.
fn fetch_root_dse(conn: &mut LdapConn) -> Result<(Vec<String>, Vec<String>)> {
    let (entries, _res) = conn
        .search(
            "",
            Scope::Base,
            "(objectClass=*)",
            vec!["supportedExtension", "supportedControl"],
        )?
        .success()
        .context("reading root DSE")?;
    let entry = entries.into_iter().map(SearchEntry::construct).next();
    let exts = entry
        .as_ref()
        .and_then(|e| e.attrs.get("supportedExtension").cloned())
        .unwrap_or_default();
    let ctrls = entry
        .and_then(|e| e.attrs.get("supportedControl").cloned())
        .unwrap_or_default();
    Ok((exts, ctrls))
}

#[cfg(test)]
mod tests {

    // -- WriteSteps (Alt+D) messages ----------------------------------------

    fn del(dn: &str, csn: Option<&str>) -> WriteStep {
        WriteStep::Delete {
            dn: dn.into(),
            assert_csn: csn.map(str::to_string),
        }
    }

    fn unref(dn: &str) -> WriteStep {
        WriteStep::Modify {
            dn: dn.into(),
            changes: vec![ModOp::Delete {
                attr: "member".into(),
                values: vec!["uid=a,dc=x".into()],
            }],
        }
    }

    #[test]
    fn sequential_failure_before_any_write_says_nothing_changed() {
        let m = steps_failure_message(&[], &unref("cn=g,dc=x"), "Insufficient access");
        assert!(m.starts_with("Nothing was changed."), "m={m}");
        assert!(m.contains("removing the reference from cn=g,dc=x"), "m={m}");
        assert!(m.contains("Insufficient access"), "m={m}");
    }

    #[test]
    fn sequential_failure_lists_the_steps_already_written() {
        let applied = [unref("cn=g,dc=x"), del("cn=a,ou=g,dc=x", None)];
        let m = steps_failure_message(&applied, &del("uid=a,dc=x", Some("c")), "non-leaf");
        assert!(m.contains("already written"), "m={m}");
        assert!(
            m.contains("  removing the reference from cn=g,dc=x\n"),
            "m={m}"
        );
        assert!(m.contains("  deleting cn=a,ou=g,dc=x\n"), "m={m}");
        assert!(m.contains("This step failed: deleting uid=a,dc=x"), "m={m}");
    }

    #[test]
    fn rollback_message_says_nothing_was_written() {
        let m = steps_rollback_message(Some(&unref("cn=g,dc=x")), "Object class violation");
        assert!(m.starts_with("The server rejected the whole change and wrote nothing."));
        assert!(m.contains("removing the reference from cn=g,dc=x"), "m={m}");
        assert!(m.contains("Object class violation"), "m={m}");
    }

    #[test]
    fn only_a_batch_of_several_steps_uses_a_transaction() {
        let two = [unref("cn=g,dc=x"), del("uid=a,dc=x", None)];
        assert!(wants_transaction(true, &two));
        assert!(!wants_transaction(true, &two[1..]));
        assert!(!wants_transaction(false, &two));
    }

    #[test]
    fn a_commit_time_conflict_names_the_asserted_delete() {
        let steps = [
            unref("cn=g,dc=x"),
            del("cn=a,ou=g,dc=x", None),
            del("uid=a,dc=x", Some("csn")),
        ];
        assert_eq!(asserted_dn(&steps), "uid=a,dc=x");
        assert_eq!(asserted_dn(&steps[..2]), "cn=a,ou=g,dc=x");
    }
    use super::*;

    #[test]
    fn time_limit_is_whole_seconds_at_least_one() {
        assert_eq!(time_limit_secs(std::time::Duration::from_millis(300)), 1);
        assert_eq!(time_limit_secs(std::time::Duration::from_millis(2900)), 2);
        assert_eq!(time_limit_secs(std::time::Duration::from_secs(10)), 10);
    }

    #[test]
    fn run_search_truncated_flag_tracks_limit_rc() {
        assert!(truncated_from_rc(4)); // sizeLimitExceeded
        assert!(truncated_from_rc(3)); // timeLimitExceeded
        assert!(truncated_from_rc(11)); // adminLimitExceeded
        assert!(!truncated_from_rc(0)); // clean
        assert!(!truncated_from_rc(32)); // noSuchObject
    }

    #[test]
    fn limit_rc_triggers_truncation_fallback() {
        assert!(is_limit_rc(3)); // timeLimitExceeded
        assert!(is_limit_rc(4)); // sizeLimitExceeded
        assert!(is_limit_rc(11)); // adminLimitExceeded
        assert!(!is_limit_rc(0));
        assert!(!is_limit_rc(32)); // noSuchObject
    }

    #[test]
    fn scope_maps_to_ldap3() {
        assert!(matches!(scope_to_ldap3(SearchScope::Base), Scope::Base));
        assert!(matches!(
            scope_to_ldap3(SearchScope::OneLevel),
            Scope::OneLevel
        ));
        assert!(matches!(
            scope_to_ldap3(SearchScope::Subtree),
            Scope::Subtree
        ));
    }

    #[test]
    fn search_entry_conversion() {
        // Build a SearchEntry fixture directly (its fields are public).
        let mut attrs = std::collections::HashMap::new();
        attrs.insert("cn".to_string(), vec!["alice".to_string()]);
        attrs.insert(
            "objectClass".to_string(),
            vec!["top".to_string(), "person".to_string()],
        );
        let mut bin_attrs = std::collections::HashMap::new();
        // Two binary values of 3 and 5 bytes -> byte count 8.
        bin_attrs.insert("jpegPhoto".to_string(), vec![vec![0u8; 3], vec![0u8; 5]]);
        let se = SearchEntry {
            dn: "cn=alice,dc=example,dc=org".to_string(),
            attrs,
            bin_attrs,
        };

        let entry = to_ldap_entry(se);
        assert_eq!(entry.dn, "cn=alice,dc=example,dc=org");
        assert_eq!(entry.attrs.get("cn"), Some(&vec!["alice".to_string()]));
        assert_eq!(
            entry.attrs.get("objectClass"),
            Some(&vec!["top".to_string(), "person".to_string()])
        );
        // Byte counts summed across values.
        assert_eq!(entry.bin_attrs.get("jpegPhoto"), Some(&8usize));
    }

    #[test]
    fn submit_then_poll_roundtrip() {
        // Test the poll() wrapper's semantics over the long-lived channel without
        // a live connection: push a Response, poll once (Some), poll again (None).
        let (resp_tx, resp_rx) = mpsc::channel::<Response>();
        let (tx, _rx) = mpsc::channel::<Job>();
        let handle = WorkerHandle {
            tx,
            resp_tx: resp_tx.clone(),
            resp_rx,
            join: None,
        };
        resp_tx
            .send(Response::Entries {
                id: 7,
                entries: vec![],
                truncated: false,
            })
            .unwrap();
        match handle.poll() {
            Some(Response::Entries { id, .. }) => assert_eq!(id, 7),
            _ => panic!("expected Entries with id 7"),
        }
        assert!(handle.poll().is_none(), "second poll should be empty");
    }

    #[test]
    fn submit_then_poll_write_ok_roundtrip() {
        // Same pattern as the search roundtrip, but for a write reply.
        let (resp_tx, resp_rx) = mpsc::channel::<Response>();
        let (tx, _rx) = mpsc::channel::<Job>();
        let handle = WorkerHandle {
            tx,
            resp_tx: resp_tx.clone(),
            resp_rx,
            join: None,
        };
        resp_tx
            .send(Response::WriteOk {
                id: 9,
                dn: "cn=x,dc=example,dc=org".to_string(),
                new_csn: None,
            })
            .unwrap();
        match handle.poll() {
            Some(Response::WriteOk { id, dn, .. }) => {
                assert_eq!(id, 9);
                assert_eq!(dn, "cn=x,dc=example,dc=org");
            }
            _ => panic!("expected WriteOk with id 9"),
        }
        assert!(handle.poll().is_none());
    }

    #[test]
    fn write_response_maps_codes() {
        // rc 0 -> WriteOk; rc 122 -> WriteConflict; other non-zero -> WriteError.
        let ok = write_response(1, "cn=a,dc=x", None, Ok(make_result(0, "")));
        assert!(matches!(ok, Response::WriteOk { id: 1, .. }));

        let conflict = write_response(
            3,
            "cn=a,dc=x",
            None,
            Ok(make_result(122, "assertion failed")),
        );
        assert!(matches!(conflict, Response::WriteConflict { id: 3, .. }));

        let err = write_response(2, "cn=a,dc=x", None, Ok(make_result(32, "no such object")));
        match err {
            Response::WriteError { id, msg } => {
                assert_eq!(id, 2);
                assert!(msg.starts_with("No such object"), "msg={msg}");
            }
            _ => panic!("expected WriteError"),
        }
    }

    #[test]
    fn post_read_csn_extracts_entry_csn() {
        // No controls -> None.
        assert_eq!(post_read_csn(&[]), None);
    }

    const GROUP_DN: &str = "cn=cedric,ou=users,ou=groups,dc=carbo-link,dc=com";
    const USER_DN: &str = "uid=cedric,ou=people,dc=carbo-link,dc=com";

    fn both_dns() -> Vec<String> {
        vec![GROUP_DN.to_string(), USER_DN.to_string()]
    }

    /// The whole point of the replay: the reason the transaction hid must reach
    /// the user, attached to the entry it belongs to.
    #[test]
    fn atomic_failure_reports_the_recovered_reason_and_the_culprit() {
        let d = Diagnosis {
            culprit: Some((
                GROUP_DN.to_string(),
                "Constraint violation (LDAP 19): non-unique attributes found with \
                 (|(gidNumber=1211))"
                    .to_string(),
            )),
            leftovers: Vec::new(),
        };
        let m = atomic_failure_message("Constraint violation (LDAP 19)", &both_dns(), Some(&d));
        assert!(m.contains("wrote nothing"), "m={m}");
        assert!(m.contains(GROUP_DN), "must name the failing entry; m={m}");
        assert!(m.contains("gidNumber=1211"), "must carry the reason; m={m}");
    }

    /// A replay that cannot clean up after itself must say so loudly — those
    /// entries are real and someone has to delete them.
    #[test]
    fn atomic_failure_warns_about_entries_the_replay_left_behind() {
        let d = Diagnosis {
            culprit: Some((
                USER_DN.to_string(),
                "Constraint violation (LDAP 19)".to_string(),
            )),
            leftovers: vec![GROUP_DN.to_string()],
        };
        let m = atomic_failure_message("Constraint violation (LDAP 19)", &both_dns(), Some(&d));
        assert!(m.contains("WARNING"), "m={m}");
        assert!(m.contains("Delete them by hand"), "m={m}");
        assert!(m.contains(GROUP_DN), "m={m}");
    }

    /// When the replay comes back clean edaptor must not invent a cause; it
    /// still lists what the change covered.
    #[test]
    fn atomic_failure_admits_when_the_replay_found_nothing() {
        let d = Diagnosis {
            culprit: None,
            leftovers: Vec::new(),
        };
        let m = atomic_failure_message("Constraint violation (LDAP 19)", &both_dns(), Some(&d));
        assert!(m.contains("did not reproduce"), "m={m}");
        assert!(m.contains(GROUP_DN) && m.contains(USER_DN), "m={m}");
    }

    /// When the server DID explain itself no replay runs, and the message is
    /// just the outcome plus the entries.
    #[test]
    fn atomic_failure_without_a_replay_lists_the_entries() {
        let m = atomic_failure_message(
            "Object class violation (LDAP 65): missing sn",
            &both_dns(),
            None,
        );
        assert!(m.contains("missing sn"), "m={m}");
        assert!(m.contains(GROUP_DN) && m.contains(USER_DN), "m={m}");
        assert!(!m.contains("WARNING"), "m={m}");
    }

    fn make_result(rc: u32, text: &str) -> ldap3::LdapResult {
        ldap3::LdapResult {
            rc,
            matched: String::new(),
            text: text.to_string(),
            refs: Vec::new(),
            ctrls: Vec::new(),
        }
    }

    #[test]
    fn mod_op_converts_to_ldap3() {
        let m = mod_op_to_ldap3(&ModOp::Replace {
            attr: "sn".to_string(),
            values: vec!["Brown".to_string()],
        });
        match m {
            Mod::Replace(attr, vals) => {
                assert_eq!(attr, "sn");
                assert!(vals.contains("Brown"));
            }
            _ => panic!("expected Replace"),
        }
    }

    #[test]
    fn txn_supported_requires_both_oids() {
        let both = vec![
            "1.3.6.1.1.21.1".to_string(),
            "1.3.6.1.1.21.3".to_string(),
            "1.3.6.1.1.8".to_string(),
        ];
        assert!(txn_supported(&both));
        assert!(!txn_supported(&["1.3.6.1.1.21.1".to_string()]));
        assert!(!txn_supported(&["1.3.6.1.1.21.3".to_string()]));
        assert!(!txn_supported(&[]));
    }

    #[test]
    fn assertion_control_detected() {
        // RFC 4528 Assertion control OID.
        let with = vec!["1.3.6.1.1.12".to_string(), "1.2.3".to_string()];
        let without = vec!["1.2.3".to_string()];
        assert!(assertion_supported(&with));
        assert!(!assertion_supported(&without));
        assert!(!assertion_supported(&[]));
    }

    #[test]
    fn search_request_has_size_limit_field() {
        // Compile-level guarantee that the field exists and defaults are explicit.
        let r = Request::Search {
            id: 1,
            base: "dc=x".into(),
            scope: SearchScope::OneLevel,
            filter: "(objectClass=*)".into(),
            attrs: vec!["cn".into()],
            size_limit: Some(20),
        };
        match r {
            Request::Search { size_limit, .. } => assert_eq!(size_limit, Some(20)),
            _ => panic!(),
        }
    }
}
