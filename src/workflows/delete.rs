//! Deleting the open entry (Alt+D): the refusals, what the delete also has to
//! touch (groups that list the entry, its companion), the dialog wording and
//! the write steps. Pure apart from [`gather`], which does two blocking reads.

use std::collections::BTreeMap;

use crate::config::relation::StoreKey;
use crate::config::widget::{ResolvedWidget, WidgetKind};
use crate::config::CompanionSpec;
use crate::form::changeset::ModOp;
use crate::ldap::worker::{LdapEntry, Request, Response, SearchScope, WorkerHandle, WriteStep};
use crate::workflows::edit_form::{EditForm, FormMode};
use crate::workflows::pick_state::escape_filter;

/// Attributes that make an entry a group's member whether or not a widget
/// declares them; used to judge whether a companion group is still in use.
const MEMBER_ATTRS: [&str; 3] = ["member", "uniqueMember", "memberUid"];

/// Most referencing groups the dialog lists before "… and N more".
const MAX_LISTED: usize = 8;

/// Why Alt+D cannot run now, as status-line text; `None` when it can.
pub fn refusal(form: Option<&EditForm>, read_only: bool) -> Option<&'static str> {
    if read_only {
        return Some("Read-only session: cannot delete.");
    }
    let Some(form) = form else {
        return Some("Select an entry to delete.");
    };
    match form.mode {
        FormMode::Create { .. } => Some("This entry is not saved yet; Alt+C discards it."),
        FormMode::Edit if form.is_dirty() => {
            Some("Save (Alt+S) or cancel (Alt+C) your changes first.")
        }
        FormMode::Edit => None,
    }
}

fn has_class(ocs: &[String], class: &str) -> bool {
    ocs.iter().any(|o| o.eq_ignore_ascii_case(class))
}

fn values_of<'a>(attrs: &'a BTreeMap<String, Vec<String>>, attr: &str) -> &'a [String] {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(attr))
        .map(|(_, v)| v.as_slice())
        .unwrap_or(&[])
}

/// One attribute value through which another entry points at the entry
/// being deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub attr: String,
    pub value: String,
    /// The value is a DN, compared with DN rules rather than exactly.
    pub is_dn: bool,
}

/// The references to look for, derived from the picker and membership widgets.
pub fn references(
    widgets: &[ResolvedWidget],
    dn: &str,
    ocs: &[String],
    attrs: &BTreeMap<String, Vec<String>>,
) -> Vec<Reference> {
    let mut out: Vec<Reference> = Vec::new();
    let mut push = |attr: &str, value: &str, is_dn: bool| {
        let dup = out.iter().any(|r| {
            r.attr.eq_ignore_ascii_case(attr)
                && (r.value == value || (is_dn && r.is_dn && dn_eq(&r.value, value)))
        });
        if !dup && !value.is_empty() {
            out.push(Reference {
                attr: attr.to_string(),
                value: value.to_string(),
                is_dn,
            });
        }
    };
    for w in widgets {
        let WidgetKind::Picker(b) = &w.kind else {
            continue;
        };
        match &b.fanout_attr {
            // A membership widget on this entry's own profile: the groups it
            // ticks hold this entry's DN in `via`.
            Some(via) => {
                let owns = w.owner_object_classes.is_empty()
                    || w.owner_object_classes.iter().any(|c| has_class(ocs, c));
                if owns {
                    push(via, dn, true);
                }
            }
            // A picker on some other profile whose candidates this entry could
            // be. The candidate search ANDs the scope's classes, so all must be
            // present; a scope without classes could hold anything.
            None => {
                let candidate = b.scope.object_classes.iter().all(|c| has_class(ocs, c));
                if !candidate {
                    continue;
                }
                match &b.store {
                    StoreKey::Dn => push(&b.attr, dn, true),
                    StoreKey::Attr(store) => {
                        for v in values_of(attrs, store) {
                            push(&b.attr, v, false);
                        }
                    }
                }
            }
        }
    }
    out
}

/// The search filter matching every entry that holds one of `refs`.
pub fn reference_filter(refs: &[Reference]) -> Option<String> {
    let terms: Vec<String> = refs
        .iter()
        .map(|r| format!("({}={})", r.attr, escape_filter(&r.value)))
        .collect();
    match terms.len() {
        0 => None,
        1 => terms.into_iter().next(),
        _ => Some(format!("(|{})", terms.concat())),
    }
}

/// The distinct attribute names in `refs`, in first-seen order.
fn reference_attrs(refs: &[Reference]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in refs {
        if !out.iter().any(|a| a.eq_ignore_ascii_case(&r.attr)) {
            out.push(r.attr.clone());
        }
    }
    out
}

fn value_matches(stored: &str, r: &Reference) -> bool {
    stored == r.value || (r.is_dn && dn_eq(stored, &r.value))
}

/// A group (or any entry) that lists the entry, and the modify removing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceHit {
    pub dn: String,
    pub changes: Vec<ModOp>,
}

/// Turn the reference search's entries into per-entry modifies.
pub fn reference_hits(
    entries: &[LdapEntry],
    refs: &[Reference],
    self_dn: &str,
) -> Vec<ReferenceHit> {
    let mut hits = Vec::new();
    for e in entries {
        if dn_eq(&e.dn, self_dn) {
            continue;
        }
        let mut changes = Vec::new();
        for attr in reference_attrs(refs) {
            // Delete the value as stored: the server matches a DN by its own
            // rules, but an exact echo of what it sent can never miss.
            let stored: Vec<String> = values_of(&e.attrs, &attr)
                .iter()
                .filter(|v| {
                    refs.iter()
                        .any(|r| r.attr.eq_ignore_ascii_case(&attr) && value_matches(v, r))
                })
                .cloned()
                .collect();
            if !stored.is_empty() {
                changes.push(ModOp::Delete {
                    attr: attr.clone(),
                    values: stored,
                });
            }
        }
        if !changes.is_empty() {
            hits.push(ReferenceHit {
                dn: e.dn.clone(),
                changes,
            });
        }
    }
    hits
}

/// DN equality, ignoring case and blanks around `,` / `=`.
pub fn dn_eq(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> String {
        s.split(',')
            .map(|rdn| {
                rdn.split('=')
                    .map(|p| p.trim().to_lowercase())
                    .collect::<Vec<_>>()
                    .join("=")
            })
            .collect::<Vec<_>>()
            .join(",")
    }
    a.eq_ignore_ascii_case(b) || norm(a) == norm(b)
}

/// Whether a companion group lists members besides the entry being deleted.
pub fn companion_has_other_members(
    companion: &BTreeMap<String, Vec<String>>,
    refs: &[Reference],
    self_dn: &str,
    self_attrs: &BTreeMap<String, Vec<String>>,
) -> bool {
    let mut own: Vec<Reference> = refs.to_vec();
    own.push(Reference {
        attr: String::new(),
        value: self_dn.to_string(),
        is_dn: true,
    });
    // A user-private group lists its user by uid even when no widget says so.
    for uid in values_of(self_attrs, "uid") {
        own.push(Reference {
            attr: String::new(),
            value: uid.clone(),
            is_dn: false,
        });
    }
    let mut attrs: Vec<String> = MEMBER_ATTRS.iter().map(|a| a.to_string()).collect();
    attrs.extend(reference_attrs(refs));
    attrs.iter().any(|attr| {
        values_of(companion, attr)
            .iter()
            .any(|v| !own.iter().any(|r| value_matches(v, r)))
    })
}

/// The companion entry the dialog offers to delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Companion {
    pub dn: String,
    pub other_members: bool,
}

/// Everything the confirm dialog shows and the write needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletePlan {
    pub dn: String,
    pub assert_csn: Option<String>,
    pub hits: Vec<ReferenceHit>,
    pub companion: Option<Companion>,
}

impl DeletePlan {
    /// The companion checkbox starts ticked only when deleting the companion
    /// cannot take anyone else's group away.
    pub fn companion_ticked_by_default(&self) -> bool {
        self.companion.as_ref().is_some_and(|c| !c.other_members)
    }

    /// The groups that get a modify: a companion being deleted needs none.
    pub fn groups_to_modify(&self, delete_companion: bool) -> Vec<&ReferenceHit> {
        let gone = self
            .companion
            .as_ref()
            .filter(|_| delete_companion)
            .map(|c| c.dn.as_str());
        self.hits
            .iter()
            .filter(|h| !gone.is_some_and(|c| dn_eq(&h.dn, c)))
            .collect()
    }

    /// The write, in order: references, companion, entry.
    pub fn steps(&self, delete_companion: bool) -> Vec<WriteStep> {
        let mut steps: Vec<WriteStep> = self
            .groups_to_modify(delete_companion)
            .into_iter()
            .map(|h| WriteStep::Modify {
                dn: h.dn.clone(),
                changes: h.changes.clone(),
            })
            .collect();
        if let Some(c) = self.companion.as_ref().filter(|_| delete_companion) {
            steps.push(WriteStep::Delete {
                dn: c.dn.clone(),
                assert_csn: None,
            });
        }
        // Last, so a failure never leaves a deleted entry that groups still
        // point at.
        steps.push(WriteStep::Delete {
            dn: self.dn.clone(),
            assert_csn: self.assert_csn.clone(),
        });
        steps
    }

    /// The dialog body above the companion checkbox.
    pub fn dialog_text(&self) -> String {
        let mut m = format!("{}\n\nThis cannot be undone.", self.dn);
        if !self.hits.is_empty() {
            m.push_str("\n\nIt is also removed from:");
            for h in self.hits.iter().take(MAX_LISTED) {
                m.push_str(&format!("\n  {}", h.dn));
            }
            if self.hits.len() > MAX_LISTED {
                m.push_str(&format!("\n  … and {} more", self.hits.len() - MAX_LISTED));
            }
        }
        m
    }

    /// The lines under the companion checkbox (its DN and, when it is still in
    /// use, a note saying so).
    pub fn companion_lines(&self) -> Option<String> {
        self.companion.as_ref().map(|c| {
            if c.other_members {
                format!("{}\n(it has other members)", c.dn)
            } else {
                c.dn.clone()
            }
        })
    }
}

/// The status line after a successful delete.
pub fn deleted_status(dn: &str, companion: Option<&str>, references: usize) -> String {
    let refs = match references {
        1 => "1 group reference".to_string(),
        n => format!("{n} group references"),
    };
    match (companion, references) {
        (None, 0) => format!("Deleted {dn}."),
        (None, _) => format!("Deleted {dn} and {refs}."),
        (Some(c), 0) => format!("Deleted {dn} and its companion {c}."),
        (Some(c), _) => format!("Deleted {dn}, its companion {c} and {refs}."),
    }
}

/// What [`gather`] needs from the open form.
#[derive(Debug, Clone)]
pub struct DeleteInput {
    pub dn: String,
    pub object_classes: Vec<String>,
    pub attrs: BTreeMap<String, Vec<String>>,
    pub assert_csn: Option<String>,
}

impl DeleteInput {
    /// The form's values as read (it is clean, so baseline = values) and its
    /// `entryCSN` when the server can assert it.
    pub fn from_form(form: &EditForm, assertion_supported: bool) -> Self {
        DeleteInput {
            dn: form.dn.clone(),
            object_classes: form.object_classes.clone(),
            attrs: form
                .fields
                .iter()
                .filter(|f| !f.baseline.is_empty())
                .map(|f| (f.label.clone(), f.baseline.clone()))
                .collect(),
            assert_csn: if assertion_supported {
                form.baseline_csn.clone()
            } else {
                None
            },
        }
    }
}

/// Blocking: find the referencing entries and the companion, and build the plan.
pub fn gather(
    worker: &WorkerHandle,
    base_dn: &str,
    input: &DeleteInput,
    widgets: &[ResolvedWidget],
    companion: Option<&CompanionSpec>,
) -> Result<DeletePlan, String> {
    let refs = references(widgets, &input.dn, &input.object_classes, &input.attrs);
    let mut hits = Vec::new();
    if let Some(filter) = reference_filter(&refs) {
        let resp = worker.request(Request::Search {
            id: 0,
            base: base_dn.to_string(),
            scope: SearchScope::Subtree,
            filter,
            attrs: reference_attrs(&refs),
            size_limit: None,
        });
        // Deleting without knowing every referencing group would leave
        // dangling members behind, so any doubt stops the delete.
        match resp {
            Ok(Response::Entries {
                truncated: true, ..
            }) => {
                return Err("The search for groups that list this entry was cut short \
                            by the server. Nothing was deleted."
                    .to_string())
            }
            Ok(Response::Entries { entries, .. }) => {
                hits = reference_hits(&entries, &refs, &input.dn);
            }
            Ok(Response::SearchError { msg, .. }) => {
                return Err(format!(
                    "Could not search for groups that list this entry: {msg}"
                ))
            }
            Ok(other) => return Err(format!("unexpected {other:?}")),
            Err(e) => return Err(e.to_string()),
        }
    }
    let companion = companion
        .and_then(|spec| crate::workflows::create::companion_dn_for(spec, &input.attrs))
        .filter(|dn| !dn_eq(dn, &input.dn))
        .and_then(|dn| read_companion(worker, &dn, &refs, input));
    Ok(DeletePlan {
        dn: input.dn.clone(),
        assert_csn: input.assert_csn.clone(),
        hits,
        companion,
    })
}

/// Read the companion; `None` when it does not exist (or cannot be read,
/// in which case it is simply not offered).
fn read_companion(
    worker: &WorkerHandle,
    dn: &str,
    refs: &[Reference],
    input: &DeleteInput,
) -> Option<Companion> {
    let mut attrs: Vec<String> = MEMBER_ATTRS.iter().map(|a| a.to_string()).collect();
    attrs.extend(reference_attrs(refs));
    let resp = worker.request(Request::Search {
        id: 0,
        base: dn.to_string(),
        scope: SearchScope::Base,
        filter: "(objectClass=*)".to_string(),
        attrs,
        size_limit: Some(1),
    });
    let Ok(Response::Entries { entries, .. }) = resp else {
        return None;
    };
    let entry = entries.into_iter().next()?;
    Some(Companion {
        other_members: companion_has_other_members(&entry.attrs, refs, &input.dn, &input.attrs),
        dn: entry.dn,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::relation::{CandidateScope, PickerBinding};

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn attrs(pairs: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        pairs.iter().map(|(k, v)| (k.to_string(), s(v))).collect()
    }

    fn picker(
        owner: &[&str],
        attr: &str,
        cand: &[&str],
        store: StoreKey,
        via: Option<&str>,
    ) -> ResolvedWidget {
        ResolvedWidget {
            owner_object_classes: s(owner),
            attr: attr.into(),
            kind: WidgetKind::Picker(PickerBinding {
                attr: attr.into(),
                scope: CandidateScope {
                    base: "dc=x".into(),
                    object_classes: s(cand),
                    search_attrs: vec![],
                    label_template: None,
                },
                store,
                select: None,
                fanout_attr: via.map(str::to_string),
            }),
        }
    }

    /// The demo config's widgets: groupOfNames `member` (DN), posixGroup
    /// `memberUid` (uid), the user's `memberOf` fan-out via `member`.
    fn demo_widgets() -> Vec<ResolvedWidget> {
        vec![
            picker(
                &["groupOfNames"],
                "member",
                &["inetOrgPerson", "posixAccount"],
                StoreKey::Dn,
                None,
            ),
            picker(
                &["posixGroup"],
                "memberUid",
                &["inetOrgPerson", "posixAccount"],
                StoreKey::Attr("uid".into()),
                None,
            ),
            picker(
                &["inetOrgPerson", "posixAccount"],
                "memberOf",
                &["groupOfNames"],
                StoreKey::Dn,
                Some("member"),
            ),
        ]
    }

    const USER: &str = "uid=a,ou=people,dc=x";

    fn user_attrs() -> BTreeMap<String, Vec<String>> {
        attrs(&[("uid", &["a"]), ("cn", &["A"])])
    }

    fn form(mode: FormMode, dirty: bool) -> EditForm {
        let mut f = crate::ui::test_support::dirty_form(USER);
        f.mode = mode;
        if !dirty {
            f.fields[0].values = f.fields[0].baseline.clone();
        }
        f
    }

    // -- refusals -----------------------------------------------------------

    #[test]
    fn refuses_without_an_open_entry() {
        assert_eq!(refusal(None, false), Some("Select an entry to delete."));
    }

    #[test]
    fn refuses_a_create_form() {
        let f = form(
            FormMode::Create {
                profile_idx: 0,
                container: "ou=people,dc=x".into(),
            },
            false,
        );
        assert_eq!(
            refusal(Some(&f), false),
            Some("This entry is not saved yet; Alt+C discards it.")
        );
    }

    #[test]
    fn refuses_a_dirty_form() {
        let f = form(FormMode::Edit, true);
        assert_eq!(
            refusal(Some(&f), false),
            Some("Save (Alt+S) or cancel (Alt+C) your changes first.")
        );
    }

    #[test]
    fn refuses_in_a_read_only_session() {
        let f = form(FormMode::Edit, false);
        assert_eq!(
            refusal(Some(&f), true),
            Some("Read-only session: cannot delete.")
        );
    }

    #[test]
    fn a_clean_edit_form_can_be_deleted() {
        let f = form(FormMode::Edit, false);
        assert_eq!(refusal(Some(&f), false), None);
    }

    // -- references -----------------------------------------------------------

    #[test]
    fn a_user_is_referenced_by_dn_in_member_and_by_uid_in_memberuid() {
        let refs = references(
            &demo_widgets(),
            USER,
            &s(&["top", "inetOrgPerson", "posixAccount"]),
            &user_attrs(),
        );
        assert_eq!(
            refs,
            vec![
                Reference {
                    attr: "member".into(),
                    value: USER.into(),
                    is_dn: true
                },
                Reference {
                    attr: "memberUid".into(),
                    value: "a".into(),
                    is_dn: false
                },
            ],
            "the fan-out's member reference is the same as the picker's and is listed once"
        );
    }

    #[test]
    fn a_group_outside_every_candidate_scope_has_no_references() {
        let refs = references(
            &demo_widgets(),
            "cn=g,ou=groups,dc=x",
            &s(&["groupOfNames"]),
            &attrs(&[("cn", &["g"])]),
        );
        assert!(refs.is_empty(), "{refs:?}");
    }

    #[test]
    fn a_candidate_scope_without_classes_matches_any_entry() {
        let w = vec![picker(&["groupOfNames"], "member", &[], StoreKey::Dn, None)];
        let refs = references(&w, "cn=x,dc=x", &s(&["device"]), &BTreeMap::new());
        assert_eq!(refs.len(), 1);
    }

    #[test]
    fn a_membership_fanout_references_the_dn_through_its_via_attribute() {
        let w = vec![picker(
            &["inetOrgPerson"],
            "memberOf",
            &["groupOfNames"],
            StoreKey::Dn,
            Some("uniqueMember"),
        )];
        let refs = references(&w, USER, &s(&["inetOrgPerson"]), &user_attrs());
        assert_eq!(
            refs,
            vec![Reference {
                attr: "uniqueMember".into(),
                value: USER.into(),
                is_dn: true
            }]
        );
    }

    #[test]
    fn a_store_attribute_the_entry_lacks_gives_no_reference() {
        let refs = references(
            &demo_widgets(),
            USER,
            &s(&["inetOrgPerson", "posixAccount"]),
            &attrs(&[("cn", &["A"])]),
        );
        assert_eq!(
            refs.iter().map(|r| r.attr.as_str()).collect::<Vec<_>>(),
            ["member"]
        );
    }

    #[test]
    fn the_filter_ors_the_references_and_escapes_values() {
        let refs = vec![
            Reference {
                attr: "member".into(),
                value: r"cn=a\2c b (x),dc=x".into(),
                is_dn: true,
            },
            Reference {
                attr: "memberUid".into(),
                value: "a*".into(),
                is_dn: false,
            },
        ];
        assert_eq!(
            reference_filter(&refs).as_deref(),
            Some(r"(|(member=cn=a\5c2c b \28x\29,dc=x)(memberUid=a\2a))")
        );
    }

    #[test]
    fn a_single_reference_needs_no_or() {
        let refs = vec![Reference {
            attr: "memberUid".into(),
            value: "a".into(),
            is_dn: false,
        }];
        assert_eq!(reference_filter(&refs).as_deref(), Some("(memberUid=a)"));
        assert_eq!(reference_filter(&[]), None);
    }

    fn entry(dn: &str, pairs: &[(&str, &[&str])]) -> LdapEntry {
        LdapEntry {
            dn: dn.into(),
            attrs: attrs(pairs),
            bin_attrs: BTreeMap::new(),
        }
    }

    #[test]
    fn hits_delete_the_stored_value_as_the_server_spells_it() {
        let refs = references(
            &demo_widgets(),
            USER,
            &s(&["inetOrgPerson", "posixAccount"]),
            &user_attrs(),
        );
        let found = vec![
            entry(
                "cn=staff,ou=groups,dc=x",
                &[("member", &["uid=b,ou=people,dc=x", "UID=a, ou=People,dc=x"])],
            ),
            entry("cn=a,ou=groups,dc=x", &[("memberUid", &["a", "b"])]),
        ];
        let hits = reference_hits(&found, &refs, USER);
        assert_eq!(
            hits,
            vec![
                ReferenceHit {
                    dn: "cn=staff,ou=groups,dc=x".into(),
                    changes: vec![ModOp::Delete {
                        attr: "member".into(),
                        values: s(&["UID=a, ou=People,dc=x"])
                    }],
                },
                ReferenceHit {
                    dn: "cn=a,ou=groups,dc=x".into(),
                    changes: vec![ModOp::Delete {
                        attr: "memberUid".into(),
                        values: s(&["a"])
                    }],
                },
            ]
        );
    }

    #[test]
    fn hits_compare_non_dn_values_exactly_and_skip_the_entry_itself() {
        let refs = vec![Reference {
            attr: "memberUid".into(),
            value: "a".into(),
            is_dn: false,
        }];
        let found = vec![
            entry("cn=g,dc=x", &[("memberUid", &["A"])]),
            entry(USER, &[("memberUid", &["a"])]),
        ];
        assert!(reference_hits(&found, &refs, USER).is_empty());
    }

    #[test]
    fn dn_equality_ignores_case_and_blanks() {
        assert!(dn_eq("uid=a,ou=People,dc=x", "UID=a, ou=people , dc = x"));
        assert!(!dn_eq("uid=a,dc=x", "uid=b,dc=x"));
    }

    // -- companion ------------------------------------------------------------

    #[test]
    fn a_companion_listing_only_the_user_has_no_other_members() {
        let refs = references(
            &demo_widgets(),
            USER,
            &s(&["inetOrgPerson", "posixAccount"]),
            &user_attrs(),
        );
        let c = attrs(&[("cn", &["a"]), ("memberUid", &["a"])]);
        assert!(!companion_has_other_members(&c, &refs, USER, &user_attrs()));
        let empty = attrs(&[("cn", &["a"])]);
        assert!(!companion_has_other_members(
            &empty,
            &refs,
            USER,
            &user_attrs()
        ));
        let by_dn = attrs(&[("member", &["UID=a,ou=people,dc=x"])]);
        assert!(!companion_has_other_members(
            &by_dn,
            &refs,
            USER,
            &user_attrs()
        ));
    }

    #[test]
    fn a_companion_listing_someone_else_has_other_members() {
        let c = attrs(&[("memberUid", &["a", "b"])]);
        assert!(companion_has_other_members(&c, &[], USER, &user_attrs()));
        let c = attrs(&[("member", &["uid=b,ou=people,dc=x"])]);
        assert!(companion_has_other_members(&c, &[], USER, &user_attrs()));
    }

    fn plan(other_members: Option<bool>) -> DeletePlan {
        DeletePlan {
            dn: USER.into(),
            assert_csn: Some("csn1".into()),
            hits: vec![
                ReferenceHit {
                    dn: "cn=staff,ou=groups,dc=x".into(),
                    changes: vec![ModOp::Delete {
                        attr: "member".into(),
                        values: s(&[USER]),
                    }],
                },
                ReferenceHit {
                    dn: "cn=a,ou=groups,dc=x".into(),
                    changes: vec![ModOp::Delete {
                        attr: "memberUid".into(),
                        values: s(&["a"]),
                    }],
                },
            ],
            companion: other_members.map(|o| Companion {
                dn: "cn=a,ou=groups,dc=x".into(),
                other_members: o,
            }),
        }
    }

    #[test]
    fn the_companion_box_is_ticked_only_without_other_members() {
        assert!(plan(Some(false)).companion_ticked_by_default());
        assert!(!plan(Some(true)).companion_ticked_by_default());
        assert!(!plan(None).companion_ticked_by_default());
    }

    #[test]
    fn steps_remove_references_then_the_companion_then_the_entry() {
        let p = plan(Some(false));
        assert_eq!(
            p.steps(true),
            vec![
                WriteStep::Modify {
                    dn: "cn=staff,ou=groups,dc=x".into(),
                    changes: p.hits[0].changes.clone()
                },
                WriteStep::Delete {
                    dn: "cn=a,ou=groups,dc=x".into(),
                    assert_csn: None
                },
                WriteStep::Delete {
                    dn: USER.into(),
                    assert_csn: Some("csn1".into())
                },
            ],
            "a companion that is deleted gets no modify"
        );
    }

    #[test]
    fn a_kept_companion_still_loses_its_reference() {
        let p = plan(Some(true));
        let steps = p.steps(false);
        assert_eq!(steps.len(), 3);
        assert!(matches!(&steps[1], WriteStep::Modify { dn, .. } if dn == "cn=a,ou=groups,dc=x"));
        assert!(matches!(&steps[2], WriteStep::Delete { dn, .. } if dn == USER));
        assert_eq!(p.groups_to_modify(false).len(), 2);
        assert_eq!(p.groups_to_modify(true).len(), 1);
    }

    #[test]
    fn the_dialog_names_the_entry_and_the_groups() {
        let text = plan(None).dialog_text();
        assert!(text.contains(USER), "{text}");
        assert!(text.contains("This cannot be undone."), "{text}");
        assert!(text.contains("It is also removed from:"), "{text}");
        assert!(text.contains("cn=staff,ou=groups,dc=x"), "{text}");
    }

    #[test]
    fn the_dialog_without_references_has_no_group_list() {
        let mut p = plan(None);
        p.hits.clear();
        assert!(!p.dialog_text().contains("removed from"));
        assert_eq!(p.companion_lines(), None);
    }

    #[test]
    fn a_long_group_list_is_cut_with_a_count() {
        let mut p = plan(None);
        p.hits = (0..12)
            .map(|i| ReferenceHit {
                dn: format!("cn=g{i},dc=x"),
                changes: vec![],
            })
            .collect();
        let text = p.dialog_text();
        assert!(text.contains("cn=g7,dc=x"), "{text}");
        assert!(!text.contains("cn=g8,dc=x"), "{text}");
        assert!(text.contains("… and 4 more"), "{text}");
    }

    #[test]
    fn the_companion_lines_say_when_it_has_other_members() {
        assert_eq!(
            plan(Some(false)).companion_lines().as_deref(),
            Some("cn=a,ou=groups,dc=x")
        );
        assert_eq!(
            plan(Some(true)).companion_lines().as_deref(),
            Some("cn=a,ou=groups,dc=x\n(it has other members)")
        );
    }

    #[test]
    fn the_status_counts_what_went_with_the_entry() {
        assert_eq!(deleted_status(USER, None, 0), format!("Deleted {USER}."));
        assert_eq!(
            deleted_status(USER, None, 1),
            format!("Deleted {USER} and 1 group reference.")
        );
        assert_eq!(
            deleted_status(USER, Some("cn=a,dc=x"), 2),
            format!("Deleted {USER}, its companion cn=a,dc=x and 2 group references.")
        );
        assert_eq!(
            deleted_status(USER, Some("cn=a,dc=x"), 0),
            format!("Deleted {USER} and its companion cn=a,dc=x.")
        );
    }

    // -- gather (blocking, answered by a recording worker) --------------------

    fn spec() -> CompanionSpec {
        CompanionSpec {
            object_classes: s(&["posixGroup"]),
            rdn_attr: "cn".into(),
            search_base: "ou=groups,dc=x".into(),
            attributes: [("cn".to_string(), "{uid}".to_string())]
                .into_iter()
                .collect(),
        }
    }

    #[test]
    fn gather_searches_references_and_reads_the_companion() {
        let (worker, rx) = WorkerHandle::recording();
        let responder = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..2 {
                let (req, reply) = rx.recv().expect("a request");
                let Request::Search {
                    base,
                    scope,
                    filter,
                    ..
                } = &req
                else {
                    panic!("expected a search, got {req:?}");
                };
                let entries = if *scope == SearchScope::Subtree {
                    vec![
                        entry("cn=staff,ou=groups,dc=x", &[("member", &[USER])]),
                        entry("cn=a,ou=groups,dc=x", &[("memberUid", &["a"])]),
                    ]
                } else {
                    vec![entry("cn=a,ou=groups,dc=x", &[("memberUid", &["a"])])]
                };
                seen.push((base.clone(), *scope, filter.clone()));
                let _ = reply.send(Response::Entries {
                    id: 0,
                    entries,
                    truncated: false,
                });
            }
            seen
        });
        let input = DeleteInput {
            dn: USER.into(),
            object_classes: s(&["inetOrgPerson", "posixAccount"]),
            attrs: user_attrs(),
            assert_csn: Some("csn1".into()),
        };
        let p = gather(&worker, "dc=x", &input, &demo_widgets(), Some(&spec())).expect("plan");
        let seen = responder.join().unwrap();
        assert_eq!(
            seen[0],
            (
                "dc=x".into(),
                SearchScope::Subtree,
                format!("(|(member={USER})(memberUid=a))")
            )
        );
        assert_eq!(seen[1].0, "cn=a,ou=groups,dc=x");
        assert_eq!(p.hits.len(), 2);
        assert_eq!(
            p.companion,
            Some(Companion {
                dn: "cn=a,ou=groups,dc=x".into(),
                other_members: false
            })
        );
        assert_eq!(p.assert_csn.as_deref(), Some("csn1"));
    }

    #[test]
    fn gather_fails_when_the_reference_search_fails() {
        let (worker, rx) = WorkerHandle::recording();
        let responder = std::thread::spawn(move || {
            let (_req, reply) = rx.recv().expect("a request");
            let _ = reply.send(Response::SearchError {
                id: 0,
                msg: "Busy".into(),
            });
        });
        let input = DeleteInput {
            dn: USER.into(),
            object_classes: s(&["inetOrgPerson", "posixAccount"]),
            attrs: user_attrs(),
            assert_csn: None,
        };
        let err = gather(&worker, "dc=x", &input, &demo_widgets(), None).unwrap_err();
        responder.join().unwrap();
        assert!(err.contains("Busy"), "{err}");
    }

    #[test]
    fn a_missing_companion_is_not_offered() {
        let (worker, rx) = WorkerHandle::recording();
        let responder = std::thread::spawn(move || {
            let (_req, reply) = rx.recv().expect("a request");
            let _ = reply.send(Response::SearchError {
                id: 0,
                msg: "No such object".into(),
            });
        });
        let input = DeleteInput {
            dn: USER.into(),
            object_classes: s(&["device"]),
            attrs: user_attrs(),
            assert_csn: None,
        };
        let p = gather(&worker, "dc=x", &input, &demo_widgets(), Some(&spec())).expect("plan");
        responder.join().unwrap();
        assert!(p.hits.is_empty());
        assert_eq!(p.companion, None);
    }
}
