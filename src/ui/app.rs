//! Program assembly: desktop, menu bar, status line, three-pane splitter, pump.

use tvision_rs::{
    self as tv, alt, Command, Constraints, Desktop, Program, Rect, Splitter, StatusDef, StatusLine,
    SystemClock, View, Window,
};

use crate::form::validate::format_validation_errors;
use crate::ui::dialog::{confirm, error, guard, guard_decision, GuardDecision, VanishedDecision};
use crate::ui::help_ctx::{hint_for, status_or_hint};
use crate::ui::panes::{
    form::FormPane,
    leaf::LeafPane,
    tree::{build_branch_nodes, TreePane},
};
use crate::ui::pump::PumpView;
use crate::ui::state::GuardTarget;
use crate::ui::widget::{widget_for, Activation};
use crate::ui::StartupAction;
use crate::ui::{
    Shared, ACTIVATE, CANCEL_EDIT, COPY, CREATE, DELETE_ENTRY, GUARD_NAV, RELOAD, REQUEST_QUIT,
    SAVE, SHOW_ERROR, STARTUP,
};
use crate::workflows::create::{resolve_create_container, CreateContainer};
use crate::workflows::save::PrepareSave;

fn init_status_line(r: Rect, state: Shared) -> Option<Box<dyn View>> {
    // Derive a fresh Rect; never mutate `r` in place — see `init_desktop`.
    let r = Rect::new(r.a.x, r.b.y - 1, r.b.x, r.b.y);
    let defs = StatusDef::list()
        .def_all(|d| {
            d.item("~Alt-N~ New", alt('n'), CREATE)
                .item("~Alt-K~ Copy", alt('k'), COPY)
                .item("~Alt-S~ Save", alt('s'), SAVE)
                .item("~Alt-C~ Cancel", alt('c'), CANCEL_EDIT)
                .item("~Alt-D~ Delete", alt('d'), DELETE_ENTRY)
                .item("~Alt-X~ Exit", alt('x'), REQUEST_QUIT)
        })
        .build();
    Some(Box::new(StatusLine::new(r, defs).with_hint(move |ctx| {
        // This runs inside draw. `try_borrow` (never `borrow`): a panic here would
        // take the whole TUI down. On `Err` (some other view's draw somehow holds
        // the borrow) fall back to the plain field hint rather than block or abort.
        // Copy the status string out and drop the guard immediately — never hold
        // it across the `hint_for` call below.
        match state.try_borrow() {
            Ok(st) => {
                let status = st.status_text().to_string();
                drop(st);
                status_or_hint(&status, ctx)
            }
            Err(_) => hint_for(ctx),
        }
    })))
}

fn init_menu_bar(r: Rect) -> Option<Box<dyn View>> {
    // Derive a fresh Rect; never mutate `r` in place — see `init_desktop`.
    let r = Rect::new(r.a.x, r.a.y, r.b.x, r.a.y + 1);
    let menu = tv::Menu::builder()
        .submenu("~F~ile", alt('f'), |m| {
            m.command_key("~N~ew", CREATE, alt('n'), "Alt-N")
                .command_key("~C~opy", COPY, alt('k'), "Alt-K")
                .command_key("~S~ave", SAVE, alt('s'), "Alt-S")
                .command_key("Cancel ~e~dits", CANCEL_EDIT, alt('c'), "Alt-C")
                .command_key("~D~elete", DELETE_ENTRY, alt('d'), "Alt-D")
                .command_key("~R~eload", RELOAD, alt('r'), "Alt-R")
                .command_key("E~x~it", REQUEST_QUIT, alt('x'), "Alt-X")
        })
        .build();
    Some(Box::new(tv::MenuBar::new(r, menu)))
}

/// Whether `do_save` reached the point of submitting the write to the worker.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SaveOutcome {
    /// The write was submitted (user confirmed the LDIF preview).
    Submitted,
    /// The save did not proceed: no form, no changes, validation error, or the
    /// user cancelled the confirm dialog.
    NotSubmitted,
}

/// Snap the leaf highlight back to the pinned form and clear nav targets.
/// Called when the guard→Save path does not submit (cancelled confirm == Stay).
/// Pure (no ctx); unit-tested.
pub(crate) fn apply_cancelled_guard_save(st: &mut crate::ui::state::UiState) {
    // Backing out of the confirm and staying on the pinned form is itself an
    // operator action: whatever status was on screen described the previous one.
    st.begin_operator_action();
    // The highlight is re-resolved from `leaf_highlight_plan` on the next
    // rebuild, which returns `Pin(current_leaf)` while the form is pinned.
    st.list_dirty = true;
    st.guard_target = None;
    st.pending_nav = None;
}

/// Guard "Stay": the operator chose to keep editing the pinned form. Mark the
/// pane that holds the abandoned navigation target dirty, so its highlight
/// re-resolves to the pinned entry/branch on the next rebuild (via
/// `leaf_highlight_plan` / `branch_highlight_plan`), and drop the target. Pure;
/// unit-tested.
pub(crate) fn apply_guard_stay(st: &mut crate::ui::state::UiState, target: &Option<GuardTarget>) {
    // Choosing to keep editing is itself an operator action: whatever status was
    // on screen described the previous one.
    st.begin_operator_action();
    match target {
        Some(GuardTarget::Branch(_)) => st.tree_dirty = true,
        _ => st.list_dirty = true,
    }
    st.guard_target = None;
}

/// What the save flow should do for a given prepare result.
pub(crate) enum SaveAction {
    Status(String),
    Error(String),
    Confirm(String), // the LDIF to preview
}

/// Pure classification of a `PrepareSave` into a dispatch action.
pub(crate) fn save_flow_action(prepared: &PrepareSave) -> SaveAction {
    match prepared {
        PrepareSave::NoChanges => SaveAction::Status("No changes.".to_string()),
        PrepareSave::Invalid(errs) => SaveAction::Error(format_validation_errors(errs)),
        PrepareSave::DiffError(e) => SaveAction::Error(e.clone()),
        PrepareSave::Ready { ldif, .. } => SaveAction::Confirm(ldif.clone()),
    }
}

/// Strip the staged-password sentinel from `pending_pw_attrs` entries in `attrs`.
/// Called when `fold_create_password` returns `None` (no matching widget) but a
/// password was staged. Restricted to the staged attr names so a real user value
/// that coincidentally matches the sentinel in another attr is never touched.
pub(crate) fn strip_sentinel_from_attrs(
    attrs: &mut std::collections::BTreeMap<String, Vec<String>>,
    pending_pw_attrs: &[String],
) {
    use crate::workflows::write_flow::STAGED_PASSWORD_SENTINEL;
    for attr in pending_pw_attrs {
        let has_sentinel = attrs
            .get(attr)
            .map(|vs| vs.iter().any(|v| v == STAGED_PASSWORD_SENTINEL))
            .unwrap_or(false);
        if has_sentinel {
            attrs.remove(attr);
        }
    }
}

/// Why `cmd` cannot run in a read-only session (`[server] read_only = true` or
/// an anonymous bind), as status-line text; `None` when it may run. Alt+D has
/// its own refusal in `workflows::delete`.
pub(crate) fn read_only_refusal(cmd: Command, read_only: bool) -> Option<&'static str> {
    if !read_only {
        return None;
    }
    if cmd == SAVE {
        Some("Read-only session: cannot save.")
    } else if cmd == CREATE || cmd == STARTUP {
        Some("Read-only session: cannot create entries.")
    } else if cmd == COPY {
        Some("Read-only session: cannot copy entries.")
    } else if cmd == ACTIVATE {
        Some("Read-only session: cannot edit.")
    } else {
        None
    }
}

/// The single seam that opens modal dialogs (has `&mut Program`). Triggered by
/// commands posted from panes / the pump.
pub(crate) fn dispatch(prog: &mut Program, cmd: Command, state: &Shared) {
    let refused = read_only_refusal(cmd, state.borrow().read_only);
    if let Some(msg) = refused {
        let mut st = state.borrow_mut();
        st.begin_operator_action();
        st.status = msg.into();
        return;
    }
    if cmd == SAVE {
        // Pressing Save is the action; whatever the status line reported — a save
        // confirmation, "No changes.", a validation error — described the
        // previous one, whether this attempt ends in a write, a no-op, an error,
        // or a cancelled confirm.
        state.borrow_mut().begin_operator_action();
        let is_create = matches!(
            state.borrow().edit_form.as_ref().map(|f| &f.mode),
            Some(crate::workflows::edit_form::FormMode::Create { .. })
        );
        if is_create {
            do_create(prog, state);
        } else {
            let _ = do_save(prog, state, None, false);
        }
    } else if cmd == RELOAD {
        // Blocking rescan; the pump broadcasts REFRESH for the list/tree because
        // adopt_structure marks both dirty. A failure must not look like a
        // successful no-op reload, so surface it in the same error modal the
        // save path uses — but only after the borrow is dropped, or the modal's
        // event loop would deadlock on a re-entrant borrow.
        let err = state.borrow_mut().reload_structure().err();
        if let Some(msg) = err {
            let (view, ok) = error::build(&msg);
            prog.exec_view_focused(view, ok);
        } else {
            // A reload may have found the open+dirty entry deleted elsewhere.
            drain_vanished_guard(prog, state);
        }
    } else if cmd == ACTIVATE {
        // Open a field's modal editor. The pane recorded which field.
        let idx = state.borrow_mut().activate_field.take();
        let Some(idx) = idx else {
            return;
        };
        // sambaSID: immediate compute, no modal. Needs the sibling `uidNumber`
        // value + `samba_domain` — context the FieldWidget trait can't see — so
        // it's handled here as a dispatch special-case rather than via `activate`.
        let is_sid = {
            let st = state.borrow();
            st.edit_form
                .as_ref()
                .and_then(|f| f.fields.get(idx))
                .map(|f| {
                    matches!(
                        f.widget_binding,
                        Some(crate::config::widget::WidgetKind::SambaSid)
                    )
                })
                .unwrap_or(false)
        };
        if is_sid {
            // Compute into a local, dropping the borrow before any mutation/exec.
            let res = {
                let st = state.borrow();
                st.edit_form.as_ref().map(|form| {
                    crate::workflows::samba_compute::samba_sid_for_form(
                        form,
                        st.samba_domain.as_ref(),
                    )
                })
            };
            match res {
                Some(Ok(sid)) => {
                    let mut st = state.borrow_mut();
                    // Record the generated SID as auto-filled so a later uidNumber
                    // edit on a create form recomputes it.
                    // Keyed like `computed_defaults` (the config's spelling), which
                    // may differ in case from the schema's field label.
                    let key = st
                        .edit_form
                        .as_ref()
                        .and_then(|f| f.fields.get(idx))
                        .and_then(|f| {
                            st.computed_defaults
                                .keys()
                                .find(|k| k.eq_ignore_ascii_case(&f.label))
                                .cloned()
                        });
                    if let Some(key) = key {
                        st.computed_written.insert(key, sid.clone());
                    }
                    st.apply_commit(idx, crate::ui::widget::CommitOutcome::SetValues(vec![sid]));
                }
                Some(Err(msg)) => {
                    let (view, ok) = error::build(&msg);
                    prog.exec_view_focused(view, ok);
                }
                None => {}
            }
            return;
        }
        // Build the editor from the field (drops the borrow before exec_view).
        let editor = {
            let st = state.borrow();
            st.edit_form
                .as_ref()
                .and_then(|f| f.fields.get(idx))
                .and_then(|field| match widget_for(field).activate(field) {
                    Activation::Modal(ed) => Some(ed),
                    Activation::Inline => None,
                })
        };
        let Some(editor) = editor else {
            return;
        };
        // Build the view (schema borrowed; Shared is an Rc clone, not a borrow).
        let (view, focus) = {
            let st = state.borrow();
            editor.into_view(st.read_flow.schema(), state.clone())
        };
        let answer = prog.exec_view_focused(view, focus);
        if answer == Command::OK {
            let outcome = state.borrow_mut().staged_commit.take();
            if let Some(outcome) = outcome {
                state.borrow_mut().apply_commit(idx, outcome);
            }
        } else {
            state.borrow_mut().staged_commit = None;
        }
    } else if cmd == GUARD_NAV {
        // A dirty-blocked navigation: ask, then act on the stashed target per variant.
        let target = state.borrow().guard_target.clone(); // Option<GuardTarget>
        match run_guard(prog) {
            GuardDecision::Save => {
                // For Leaf: pass dn+ocs as the post-save nav; for Branch: just persist.
                let nav = match &target {
                    Some(GuardTarget::Leaf(dn, ocs)) => Some((dn.clone(), ocs.clone())),
                    _ => None, // branch save: persist, then tree re-requests
                };
                if do_save(prog, state, nav, false) == SaveOutcome::NotSubmitted {
                    // Cancelled confirm or no-op: revert highlight to the pinned form.
                    let mut st = state.borrow_mut();
                    match target {
                        // The highlight is re-resolved from `branch_highlight_plan` on
                        // the next rebuild, which returns `Pin(current_branch)` while
                        // the form is pinned.
                        Some(GuardTarget::Branch(_)) => {
                            st.tree_dirty = true;
                            st.guard_target = None;
                        }
                        _ => apply_cancelled_guard_save(&mut st),
                    }
                } else if let Some(GuardTarget::Branch(dn)) = target {
                    // Save submitted: switch the branch now (form will reload clean).
                    let mut st = state.borrow_mut();
                    st.commit_branch(dn);
                    st.guard_target = None;
                }
            }
            GuardDecision::Discard => {
                // discard_edits sets form_needs_render; re-read drives REFRESH via pump.
                discard_edits(state);
                match target {
                    Some(GuardTarget::Leaf(dn, ocs)) => state.borrow_mut().reread_public(&dn, &ocs),
                    Some(GuardTarget::Branch(dn)) => {
                        state.borrow_mut().commit_branch(dn);
                    }
                    // Vanished never reaches GUARD_NAV: it is raised by
                    // adopt_structure and drained by the RELOAD arm's own dialog
                    // (Task 7), not by a blocked navigation.
                    Some(GuardTarget::Vanished(_)) | None => {}
                }
                state.borrow_mut().guard_target = None;
            }
            GuardDecision::Stay => {
                // Keep editing the pinned form; the highlight re-resolves on the
                // next rebuild (branch_/leaf_highlight_plan → Pin the pinned DN).
                let mut st = state.borrow_mut();
                apply_guard_stay(&mut st, &target);
            }
        }
    } else if cmd == REQUEST_QUIT {
        let dirty = state
            .borrow()
            .edit_form
            .as_ref()
            .map(|f| f.is_dirty())
            .unwrap_or(false);
        if !dirty {
            prog.end_modal(Command::QUIT); // sets end_state → run loop ends
            return;
        }
        match run_guard(prog) {
            GuardDecision::Save => {
                let _ = do_save(prog, state, None, true);
            }
            GuardDecision::Discard => prog.end_modal(Command::QUIT),
            GuardDecision::Stay => {}
        }
    } else if cmd == CREATE {
        // Container = the current branch.
        let container = state.borrow().current_branch.clone();
        let Some(container) = container else {
            state.borrow_mut().status = "Select a container first.".into();
            return;
        };
        let idxs = {
            let st = state.borrow();
            crate::workflows::create::profiles_for_container(&st.profiles, &container)
        };
        match idxs.as_slice() {
            [] => {
                state.borrow_mut().status = "No profile for this container.".into();
            }
            [only] => open_create_with_container_rule(prog, state, *only, &container),
            _ => {
                // >1: run the chooser, then open the chosen profile.
                let names: Vec<String> = {
                    let st = state.borrow();
                    idxs.iter().map(|i| st.profiles[*i].name.clone()).collect()
                };
                let (view, focus) = crate::ui::dialog::profile_chooser::build(names, state.clone());
                if prog.exec_view_focused(view, focus) == Command::OK {
                    let chosen = state.borrow_mut().chosen_profile.take();
                    if let Some(rel) = chosen {
                        if let Some(idx) = idxs.get(rel) {
                            open_create_with_container_rule(prog, state, *idx, &container);
                        }
                    }
                } else {
                    state.borrow_mut().chosen_profile = None;
                }
            }
        }
    } else if cmd == COPY {
        open_copy(state);
    } else if cmd == CANCEL_EDIT {
        state.borrow_mut().cancel_form();
    } else if cmd == DELETE_ENTRY {
        do_delete(prog, state);
    } else if cmd == SHOW_ERROR {
        // A concurrent-modification prompt takes precedence over a plain write error.
        // Borrow discipline: `take()` returns an owned `ConflictPrompt`, so no
        // `Ref`/`RefMut` is held across `exec_view_focused`.
        let conflict = state.borrow_mut().last_conflict.take();
        if let Some(c) = conflict {
            let (view, focus) = crate::ui::dialog::conflict::build(&c.text);
            let answer = prog.exec_view_focused(view, focus);
            let decision = crate::ui::dialog::conflict_decision(answer);
            if decision == crate::ui::dialog::ConflictDecision::Overwrite {
                // Force our version: adopt the server's current version (CSN and
                // values) as the baseline, then re-run the ordinary save path. It
                // asserts the current version, so the write is accepted, and its
                // diff replaces the other client's values with ours.
                state
                    .borrow_mut()
                    .adopt_server_version(c.fresh_csn, &c.fresh_values);
                let _ = do_save(prog, state, None, c.quit_after);
            } else if decision == crate::ui::dialog::ConflictDecision::Reload {
                // Reload: discard our edits and re-read the entry fresh.
                let ocs = state
                    .borrow()
                    .edit_form
                    .as_ref()
                    .map(|f| f.object_classes.clone())
                    .unwrap_or_default();
                let mut st = state.borrow_mut();
                st.edit_form = None;
                st.reread_public(&c.dn, &ocs);
            }
            // else (keep editing): leave the form as-is; the old CSN stays asserted
            // so the next plain save conflicts again rather than clobbering.
            return;
        }
        let msg = state.borrow_mut().last_write_error.take();
        if let Some(msg) = msg {
            let (view, ok) = error::build(&msg);
            prog.exec_view_focused(view, ok);
        }
    } else if cmd == STARTUP {
        let action = state.borrow_mut().pending_startup.take();
        match action {
            Some(StartupAction::Create {
                profile_idx,
                container,
            }) => {
                open_create(state, profile_idx, &container);
            }
            Some(StartupAction::ChooseThenCreate { container }) => {
                let (idxs, names): (Vec<usize>, Vec<String>) = {
                    let st = state.borrow();
                    let idxs = crate::workflows::create::chooser_profiles(
                        &st.profiles,
                        container.as_deref(),
                    );
                    let names = idxs.iter().map(|i| st.profiles[*i].name.clone()).collect();
                    (idxs, names)
                };
                if names.is_empty() {
                    state.borrow_mut().status = "No profiles configured.".into();
                    return;
                }
                let (view, focus) = crate::ui::dialog::profile_chooser::build(names, state.clone());
                if prog.exec_view_focused(view, focus) == Command::OK {
                    let chosen = state.borrow_mut().chosen_profile.take();
                    if let Some(idx) = chosen.and_then(|rel| idxs.get(rel).copied()) {
                        let dn = container
                            .clone()
                            .unwrap_or_else(|| state.borrow().profiles[idx].search_base.clone());
                        if dn.trim().is_empty() {
                            state.borrow_mut().status =
                                "Profile has no search_base; pass --container.".into();
                            return;
                        }
                        open_create(state, idx, &dn);
                    }
                } else {
                    state.borrow_mut().chosen_profile = None;
                }
            }
            None => {}
        }
    }
}

/// The form's current values, ready for an ADD. Empty attributes are dropped —
/// LDAP rejects an attribute carrying no values.
fn recreate_attrs(
    form: &crate::workflows::edit_form::EditForm,
) -> std::collections::BTreeMap<String, Vec<String>> {
    form.to_edit_entry()
        .attrs
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

/// If a reload/rescan left a `GuardTarget::Vanished` (the open+dirty entry was
/// deleted elsewhere), ask the operator: Re-create / Discard / Keep editing.
/// A no-op when the target is not `Vanished`.
fn drain_vanished_guard(prog: &mut Program, state: &Shared) {
    let dn = match state.borrow().guard_target.clone() {
        Some(GuardTarget::Vanished(dn)) => dn,
        _ => return,
    };
    let (view, keep) = crate::ui::dialog::vanished::build(&dn);
    let answer = prog.exec_view_focused(view, keep);
    match crate::ui::dialog::vanished_decision(answer) {
        VanishedDecision::KeepEditing => {}
        VanishedDecision::Discard => {
            // No re-read: the DN is gone, so the read would fail.
            let mut st = state.borrow_mut();
            st.edit_form = None;
            st.current_leaf = None;
            st.form_needs_render = true;
            st.list_dirty = true;
        }
        VanishedDecision::Recreate => {
            let Some(attrs) = state.borrow().edit_form.as_ref().map(recreate_attrs) else {
                state.borrow_mut().guard_target = None;
                return;
            };
            // Behind the same LDIF preview as every other write: this resurrects
            // an entry someone deliberately deleted, and it must not be the one
            // unconfirmed write in the app. Borrow dropped before exec_view — the
            // draw path borrows too.
            let ldif = crate::ldap::ldif::render_add(&dn, &attrs);
            let (view, save) = crate::ui::dialog::confirm::build(&ldif);
            if prog.exec_view_focused(view, save) != Command::OK {
                state.borrow_mut().guard_target = None;
                return; // cancel: keep the form and its edits
            }
            let mut st = state.borrow_mut();
            let crate::ui::state::UiState {
                worker, write_flow, ..
            } = &mut *st;
            if let Some(w) = worker.as_ref() {
                // rc 68 (entryAlreadyExists) rejects this safely if another client
                // re-created the DN meanwhile.
                let _ = write_flow.submit_create(w, &dn, attrs, false);
            }
        }
    }
    state.borrow_mut().guard_target = None;
}

/// Resolve the create container for `profile_idx` under `current_branch`, asking via
/// a modal when the branch sits above the profile's home OU, then open the create
/// form. Cancelling the container prompt aborts the create.
fn open_create_with_container_rule(
    prog: &mut Program,
    state: &Shared,
    profile_idx: usize,
    current_branch: &str,
) {
    let search_base = state.borrow().profiles[profile_idx].search_base.clone();
    match resolve_create_container(current_branch, &search_base) {
        CreateContainer::Unambiguous(dn) => open_create(state, profile_idx, &dn),
        CreateContainer::Ask { here, home } => {
            let (view, focus) = crate::ui::dialog::container_chooser::build(
                here.clone(),
                home.clone(),
                state.clone(),
            );
            if prog.exec_view_focused(view, focus) == Command::OK {
                let choice = state.borrow_mut().chosen_container.take();
                match choice {
                    Some(0) => open_create(state, profile_idx, &here),
                    Some(1) => open_create(state, profile_idx, &home),
                    _ => {}
                }
            } else {
                state.borrow_mut().chosen_container = None;
            }
        }
    }
}

/// Build a create-mode form for `profile_idx` under `container`, install it, and
/// post a background scan for every autonumber field (`‹allocating…›` placeholder
/// while the scan is in flight).
fn open_create(state: &Shared, profile_idx: usize, container: &str) {
    // Opening the create form is a new operator action: whatever the status
    // line reported described the previous one.
    state.borrow_mut().begin_operator_action();
    install_create_form(state, profile_idx, |schema, profile| {
        crate::workflows::create::build_create_form(schema, profile, profile_idx, container)
    });
}

/// Alt+D: delete the open entry. Refusals go to the status line; otherwise the
/// groups that list the entry and its companion are looked up (blocking, like
/// a save's group pre-reads), the confirmation is shown, and the batch is
/// submitted: references first, then the companion, then the entry.
fn do_delete(prog: &mut Program, state: &Shared) {
    use crate::workflows::delete::{gather, refusal, DeleteInput};
    state.borrow_mut().begin_operator_action();
    let refused = {
        let st = state.borrow();
        refusal(st.edit_form.as_ref(), st.read_only)
    };
    if let Some(msg) = refused {
        state.borrow_mut().status = msg.into();
        return;
    }
    let planned = {
        let st = state.borrow();
        let (Some(form), Some(worker)) = (st.edit_form.as_ref(), st.worker.as_ref()) else {
            return;
        };
        let input = DeleteInput::from_form(form, st.assertion_supported);
        let companion = crate::ui::state::profile_for(&st.profiles, &form.object_classes)
            .and_then(|p| p.companion.as_ref());
        gather(worker, &st.base_dn, &input, &st.resolved_widgets, companion)
    };
    let plan = match planned {
        Ok(p) => p,
        Err(msg) => {
            let (view, ok) = error::build(&msg);
            prog.exec_view_focused(view, ok);
            return;
        }
    };
    let comp_text = plan.companion_lines();
    let (view, box_id) = crate::ui::dialog::delete::build(
        &plan.dialog_text(),
        comp_text
            .as_deref()
            .map(|t| (t, plan.companion_ticked_by_default())),
    );
    let (answer, ticked) = prog.exec_view_with(view, |v, cmd| {
        let value = box_id.and_then(|id| v.find_mut(id)).and_then(|b| b.value());
        (cmd, crate::ui::dialog::delete::ticked(value))
    });
    if answer != crate::ui::dialog::delete::DELETE {
        state.borrow_mut().status = "Nothing deleted.".into();
        return;
    }
    let delete_companion = ticked && plan.companion.is_some();
    let references = plan.groups_to_modify(delete_companion).len();
    let companion = plan
        .companion
        .as_ref()
        .filter(|_| delete_companion)
        .map(|c| c.dn.clone());
    let steps = plan.steps(delete_companion);
    let mut st = state.borrow_mut();
    let atomic = st.server_supports_txn;
    let crate::ui::state::UiState {
        worker, write_flow, ..
    } = &mut *st;
    let submitted = match worker.as_ref() {
        Some(w) => write_flow
            .submit_delete(w, &plan.dn, steps, companion, references, atomic)
            .map_err(|e| e.to_string()),
        None => Err("not connected".to_string()),
    };
    st.status = match submitted {
        Ok(()) => format!("Deleting {}…", plan.dn),
        Err(e) => format!("Delete failed: {e}"),
    };
}

/// Copy (#45): open a create form next to the open entry, seeded with its
/// classes and values (see `workflows::copy`). Refusals (no entry, unsaved
/// edits, a create form) go to the status line.
fn open_copy(state: &Shared) {
    use crate::workflows::copy::{build_copy_form, copy_profile, copy_source};
    state.borrow_mut().begin_operator_action();
    let src = state.borrow().edit_form.as_ref().map(copy_source);
    let src = match src {
        None => {
            state.borrow_mut().status = "Select an entry to copy.".into();
            return;
        }
        Some(Err(msg)) => {
            state.borrow_mut().status = msg;
            return;
        }
        Some(Ok(src)) => src,
    };
    let profile = {
        let st = state.borrow();
        copy_profile(
            crate::ui::state::profile_for(&st.profiles, &src.object_classes),
            &src,
        )
    };
    let idx = state.borrow_mut().install_copy_profile(profile);
    install_create_form(state, idx, |schema, profile| {
        build_copy_form(schema, profile, idx, &src)
    });
    state.borrow_mut().status = format!("Copy of {}: type a new {}.", src.dn, src.rdn_attr);
}

/// Install a create-mode form built by `build` for `profile_idx`: widget
/// bindings, live templates and computed defaults from the profile, pane focus,
/// and a background scan for every autonumber field (`‹allocating…›`
/// placeholder while the scan is in flight).
fn install_create_form(
    state: &Shared,
    profile_idx: usize,
    build: impl FnOnce(
        &crate::schema::SchemaModel,
        &crate::config::EntryProfile,
    ) -> (
        crate::workflows::edit_form::EditForm,
        Vec<crate::workflows::create::AllocRequest>,
    ),
) {
    let form_and_reqs = {
        let st = state.borrow();
        build(st.read_flow.schema(), &st.profiles[profile_idx])
    };
    let (mut form, autonum) = form_and_reqs;
    // Set placeholder text in each autonumber field before installing the form.
    for req in &autonum {
        if let Some(f) = form
            .fields
            .iter_mut()
            .find(|f| f.label.eq_ignore_ascii_case(req.attr()))
        {
            f.values = vec![crate::ui::state::ALLOC_PLACEHOLDER.to_string()];
        }
    }
    // Apply profile-driven widget bindings (Password / Choice / Picker / …) before
    // installing the form. The borrow is released before the mut-borrow below.
    {
        let st = state.borrow();
        let ocs = form.object_classes.clone();
        let samba_enabled = st.samba_domain.is_some();
        let resolver = crate::config::resolver::WidgetResolver::new(
            st.read_flow.schema(),
            &st.profiles,
            &st.resolved_widgets,
            samba_enabled,
        );
        crate::workflows::widget_bind::apply_widget_bindings(&mut form, &resolver, &ocs);
    }
    // Build the create-mode live-template latches + computed-default map from the
    // profile's defaults.
    let (live, computed) = {
        let st = state.borrow();
        let d = &st.profiles[profile_idx].defaults;
        (
            crate::config::defaults::live_templates(d),
            crate::config::defaults::computed_defaults(d),
        )
    };
    let mut st = state.borrow_mut();
    st.edit_form = Some(form);
    st.live_templates = live;
    st.computed_defaults = computed;
    st.computed_written.clear();
    // Compute any `{auto:…}` default whose inputs are already available (e.g. a
    // literal `uidNumber`); autonumber-backed inputs fill later via the alloc hook.
    st.recompute_computed_defaults();
    st.form_needs_render = true;
    // A fresh create form should take pane-level focus so the operator can type
    // straight away (Alt-N lands them in panel 3, not the tree/list they came from).
    // The form pane consumes this flag on its next event.
    st.focus_form_request = true;
    // Post a background scan for each autonumber field (split-borrow idiom: worker
    // and alloc_flow are borrowed disjointly from st).
    // A scan that cannot be submitted fails like a scan that failed: the
    // placeholder goes and the status line says why.
    let mut failed = Vec::new();
    if !autonum.is_empty() {
        let base_dn = st.base_dn.clone();
        let crate::ui::state::UiState {
            worker, alloc_flow, ..
        } = &mut *st;
        for req in &autonum {
            let submitted = match (worker.as_ref(), req) {
                (None, _) => Err(anyhow::anyhow!("not connected")),
                (Some(w), crate::workflows::create::AllocRequest::Range { attr, min, max }) => {
                    alloc_flow.request(w, &base_dn, attr, *min, *max)
                }
                (Some(w), crate::workflows::create::AllocRequest::Detected { attr, spec }) => {
                    alloc_flow.request_detected(w, &base_dn, attr, spec.clone())
                }
            };
            if let Err(e) = submitted {
                failed.push(crate::workflows::alloc_flow::AllocOutcome::Failed {
                    attr: req.attr().to_string(),
                    msg: format!("Could not allocate {}: {e}", req.attr()),
                });
            }
        }
    }
    for out in failed {
        st.apply_alloc_outcome(out);
    }
}

/// Run the guard modal and decode the answer. (`exec_view` re-enters the loop; the
/// pump keeps draining, so an in-flight write still completes.)
fn run_guard(prog: &mut Program) -> GuardDecision {
    let (view, save) = guard::build();
    let answer = prog.exec_view_focused(view, save);
    guard_decision(answer)
}

/// Prepare → (Status | Error | Confirm→submit). `nav` is a post-save navigation
/// target (guard-nav case); `quit_after` defers a quit until the write lands.
/// Returns `SaveOutcome::Submitted` only when the write was handed off to the
/// worker; every other path returns `SaveOutcome::NotSubmitted`.
fn do_save(
    prog: &mut Program,
    state: &Shared,
    nav: Option<(String, Vec<String>)>,
    quit_after: bool,
) -> SaveOutcome {
    // A number still being allocated must not be saved as its placeholder. Checked
    // before the combined-save branch, so both save paths are covered.
    {
        let mut st = state.borrow_mut();
        let pending = st
            .edit_form
            .as_ref()
            .and_then(crate::workflows::write_flow::alloc_pending_status);
        if let Some(msg) = pending {
            st.status = msg;
            st.guard_target = None;
            return SaveOutcome::NotSubmitted;
        }
    }
    // Fix 3: TLS gate — belt-and-suspenders (editor already refuses when unencrypted).
    {
        let st = state.borrow();
        if st.pending_password.is_some() && !st.connection_encrypted {
            drop(st);
            let (view, ok) = error::build("Changing a password requires an encrypted connection.");
            prog.exec_view_focused(view, ok);
            return SaveOutcome::NotSubmitted;
        }
    }
    // Combined membership save: when a fan-out (membership) field changed, plan a
    // multi-entry write (own MODIFY + one MODIFY per touched group) instead of a
    // single-entry MODIFY. A membership change MUST take this branch — the
    // overlay-maintained back-ref (e.g. `memberOf`) is never written directly.
    let is_combined = {
        let st = state.borrow();
        st.edit_form
            .as_ref()
            .map(form_has_fanout_change)
            .unwrap_or(false)
    };
    if is_combined {
        return do_combined_save(prog, state, nav, quit_after);
    }
    // 1. Prepare (borrow, compute, drop borrow before any exec_view / submit).
    let prepared = {
        let st = state.borrow();
        match st.edit_form.as_ref() {
            None => return SaveOutcome::NotSubmitted,
            Some(form) => st.write_flow.prepare(
                form,
                st.read_flow.schema(),
                st.pending_password.as_deref(),
                &st.resolved_widgets,
            ),
        }
    };
    match save_flow_action(&prepared) {
        SaveAction::Status(s) => {
            let mut st = state.borrow_mut();
            st.status = s;
            st.guard_target = None;
            st.form_needs_render = true; // repaints on the next pump tick
            SaveOutcome::NotSubmitted
        }
        SaveAction::Error(text) => {
            let (view, ok) = error::build(&text);
            prog.exec_view_focused(view, ok);
            SaveOutcome::NotSubmitted
        }
        SaveAction::Confirm(ldif) => {
            // Focus the Save button so Enter confirms — without it the modal opens
            // with Cancel focused (firstMatch picks the last-inserted selectable).
            let (view, save) = confirm::build(&ldif);
            if prog.exec_view_focused(view, save) != Command::OK {
                return SaveOutcome::NotSubmitted; // Cancel: keep editing.
            }
            // 2. Submit the plan we prepared. Re-extract Ready for the plan/dn.
            if let PrepareSave::Ready { plan, dn, .. } = prepared {
                let mut st = state.borrow_mut();
                st.pending_nav = nav;
                st.guard_target = None;
                st.pending_password = None; // cleartext consumed; clear before worker picks it up

                // Assert the baseline entryCSN so a stale write is rejected (rc 122)
                // rather than silently clobbering a concurrent change — but only
                // when the server actually supports the assertion control.
                let assert_csn = if st.assertion_supported {
                    st.edit_form.as_ref().and_then(|f| f.baseline_csn.clone())
                } else {
                    // Blind path: warn once per session that concurrent edits by
                    // another client may be silently lost (no optimistic-concurrency
                    // protection available on this server).
                    if !st.concurrency_warned {
                        st.status = "Server does not support optimistic concurrency; \
                                     concurrent edits may be lost."
                            .to_string();
                        st.concurrency_warned = true;
                    }
                    None
                };
                let crate::ui::state::UiState {
                    worker, write_flow, ..
                } = &mut *st;
                if let Some(w) = worker.as_ref() {
                    let _ = write_flow.submit(w, plan, &dn, assert_csn, quit_after);
                } else {
                    return SaveOutcome::NotSubmitted;
                }
            }
            SaveOutcome::Submitted
        }
    }
}

/// True when the form has a fan-out (membership) field whose current value set
/// differs from its baseline — the trigger for the combined-save path.
fn form_has_fanout_change(form: &crate::workflows::edit_form::EditForm) -> bool {
    let fanout = form.fanout_labels();
    if fanout.is_empty() {
        return false;
    }
    form.fields.iter().any(|f| {
        fanout.contains(&f.label)
            && !crate::workflows::edit_form::value_set_eq(&f.current_values(), &f.baseline)
    })
}

/// Combined membership save: plan a multi-entry write (own MODIFY + one MODIFY per
/// touched group), confirm the combined LDIF, then submit the fan-out batch.
/// Mirrors [`do_save`]'s borrow discipline — the planning borrow drops before any
/// `exec_view_focused`; the submit takes a fresh `borrow_mut` scoped so the
/// `UiState` destructure drops before the dialog calls.
fn do_combined_save(
    prog: &mut Program,
    state: &Shared,
    nav: Option<(String, Vec<String>)>,
    quit_after: bool,
) -> SaveOutcome {
    use crate::workflows::save::PlanCombined;
    // 1. Plan (borrow, compute, drop borrow before any exec_view / submit).
    let plan = {
        let st = state.borrow();
        match st.edit_form.as_ref() {
            None => return SaveOutcome::NotSubmitted,
            Some(form) => st.write_flow.prepare_combined(
                form,
                st.read_flow.schema(),
                st.pending_password.as_deref(),
                &st.resolved_widgets,
            ),
        }
    };
    match plan {
        PlanCombined::NoChanges => {
            let mut st = state.borrow_mut();
            st.status = "No changes.".to_string();
            st.guard_target = None;
            st.form_needs_render = true; // repaints on the next pump tick
            SaveOutcome::NotSubmitted
        }
        PlanCombined::Invalid(errs) => {
            let (view, ok) = error::build(&format_validation_errors(&errs));
            prog.exec_view_focused(view, ok);
            SaveOutcome::NotSubmitted
        }
        PlanCombined::DiffError(e) => {
            let (view, ok) = error::build(&e);
            prog.exec_view_focused(view, ok);
            SaveOutcome::NotSubmitted
        }
        PlanCombined::RenameWithMembershipUnsupported => {
            let (view, ok) = error::build(
                "Rename and membership changes can't be saved together — \
                 do them as separate saves.",
            );
            prog.exec_view_focused(view, ok);
            SaveOutcome::NotSubmitted
        }
        PlanCombined::Ready(combined) => {
            let reread_dn = combined.own_dn.clone();
            // M5c: live, schema-gated group-member fetch (blocking) so last-member
            // pre-validation runs client-side. Only MUST-membership groups are
            // populated; MAY groups (e.g. posixGroup memberUid) are exempt.
            // Alongside it, a per-group entryCSN pre-read (Task 8) so each fan-out
            // leg's MODIFY can assert its group's CSN — a concurrent membership
            // change on that group then surfaces as a Conflict leg instead of a
            // raw LDAP error. Both the group CSNs and the own-entry CSN are gated
            // on `st.assertion_supported`, mirroring the plain-save idiom at
            // `do_save` (~line 568): a server that exposes a readable `entryCSN`
            // but does not advertise the RFC 4528 Assertion control would reject
            // a critical assertion with rc 12 (unavailableCriticalExtension), so
            // every leg must stay blind (`assert_csn: None`) on such servers.
            let (group_members, group_csns, own_assert_csn) = {
                // Safe to hold this read borrow across the blocking worker.request: it's a
                // synchronous channel round-trip in dispatch (no event-loop pump → no reentrant borrow).
                let st = state.borrow();
                let assertion_supported = st.assertion_supported;
                match (st.worker.as_ref(), st.edit_form.as_ref()) {
                    (Some(w), Some(form)) => {
                        let group_csns = if assertion_supported {
                            crate::workflows::write_flow::fetch_group_csns(w, &combined.fanout)
                        } else {
                            std::collections::HashMap::new()
                        };
                        let own_assert_csn = if assertion_supported {
                            form.baseline_csn.clone()
                        } else {
                            None
                        };
                        (
                            crate::workflows::write_flow::fetch_group_members_for_must(
                                w,
                                st.read_flow.schema(),
                                &combined.fanout,
                            ),
                            group_csns,
                            own_assert_csn,
                        )
                    }
                    _ => (
                        std::collections::HashMap::new(),
                        std::collections::HashMap::new(),
                        None,
                    ),
                }
            };
            // Refuse BEFORE showing the confirm if a removal would empty a MUST group.
            if let Some(msg) = crate::workflows::save::last_member_block(
                &combined.fanout,
                &group_members,
                &combined.own_dn,
            ) {
                let (view, ok) = error::build(&msg);
                prog.exec_view_focused(view, ok);
                return SaveOutcome::NotSubmitted;
            }
            // Focus the Save button so Enter confirms (firstMatch would pick Cancel).
            let (view, save) = confirm::build(&combined.ldif);
            if prog.exec_view_focused(view, save) != Command::OK {
                return SaveOutcome::NotSubmitted; // Cancel: keep editing.
            }
            // Submit the batch. Scope the borrow so the `UiState` destructure drops
            // before any error dialog `exec_view_focused`. `submit_combined` re-runs
            // `last_member_block` as defense-in-depth.
            let submit_result = {
                let mut st = state.borrow_mut();
                st.pending_nav = nav;
                st.guard_target = None;
                st.pending_password = None; // cleartext consumed; clear before worker picks it up
                let crate::ui::state::UiState {
                    worker, write_flow, ..
                } = &mut *st;
                worker.as_ref().map(|w| {
                    write_flow.submit_combined(
                        w,
                        combined,
                        &group_members,
                        &group_csns,
                        own_assert_csn,
                        &reread_dn,
                        quit_after,
                    )
                })
            };
            match submit_result {
                Some(Ok(())) => SaveOutcome::Submitted,
                Some(Err(msg)) => {
                    let (view, ok) = error::build(&msg);
                    prog.exec_view_focused(view, ok);
                    SaveOutcome::NotSubmitted
                }
                None => SaveOutcome::NotSubmitted,
            }
        }
    }
}

/// Validate the create-mode form, confirm with the user, then submit an ADD.
/// Borrow discipline: the `plan_create` borrow drops before any `exec_view_focused`
/// call; on OK a fresh `borrow_mut` is taken using the split-borrow idiom.
fn do_create(prog: &mut Program, state: &Shared) {
    use crate::workflows::create::{
        fold_create_password, now_unix_secs_or_zero, plan_create, CreatePrep,
    };
    use crate::workflows::edit_form::FormMode;
    // 1. Compute the plan + extract pending password (borrow drops before exec_view).
    let (prep, pending, pending_pw_attrs, resolved_widgets, companion_spec) = {
        let st = state.borrow();
        let Some(form) = st.edit_form.as_ref() else {
            return;
        };
        let FormMode::Create {
            profile_idx,
            container,
        } = &form.mode
        else {
            return;
        };
        let profile = &st.profiles[*profile_idx];
        let companion_spec = profile.companion.clone();
        let prep = plan_create(
            st.read_flow.schema(),
            profile,
            container,
            &form.to_edit_entry(),
        );
        let pending = st.pending_password.clone();
        let pending_pw_attrs = st.pending_password_attrs.clone();
        let resolved_widgets = st.resolved_widgets.clone();
        (
            prep,
            pending,
            pending_pw_attrs,
            resolved_widgets,
            companion_spec,
        )
    };
    match prep {
        CreatePrep::Error(msg) => {
            let (view, ok) = crate::ui::dialog::error::build(&msg);
            prog.exec_view_focused(view, ok);
        }
        CreatePrep::Confirm {
            dn,
            mut attrs,
            ldif,
            ..
        } => {
            // Fix 3: TLS gate — belt-and-suspenders (editor already refuses when unencrypted).
            if pending.is_some() && !state.borrow().connection_encrypted {
                let (view, ok) = crate::ui::dialog::error::build(
                    "Changing a password requires an encrypted connection.",
                );
                prog.exec_view_focused(view, ok);
                return;
            }
            // Fold any staged password into attrs; get the masked LDIF preview.
            let masked = fold_create_password(
                &dn,
                &mut attrs,
                pending.as_deref(),
                &resolved_widgets,
                now_unix_secs_or_zero(),
            );
            // Fix 1: if no password widget matched the entry's object classes, the
            // sentinel was NOT replaced by the real password — strip it so the ADD
            // never sends "••••••" as an attribute value.
            if masked.is_none() && pending.is_some() {
                strip_sentinel_from_attrs(&mut attrs, &pending_pw_attrs);
            }
            let ldif = masked.unwrap_or(ldif);

            // Plan the companion (if declared) against the primary's final attrs.
            let companion = match &companion_spec {
                Some(spec) => {
                    let planned = {
                        let st = state.borrow();
                        crate::workflows::create::plan_companion(
                            spec,
                            &attrs,
                            st.read_flow.schema(),
                        )
                    };
                    match planned {
                        Ok(c) => Some(c),
                        Err(msg) => {
                            let (view, ok) = crate::ui::dialog::error::build(&msg);
                            prog.exec_view_focused(view, ok);
                            return; // companion invalid → abort the whole create
                        }
                    }
                }
                None => None,
            };

            // Preview: primary stanza, then the companion stanza when present.
            let preview = match &companion {
                Some(c) => format!("# New entry\n{ldif}\n# Companion entry\n{}", c.ldif),
                None => ldif,
            };
            let (view, save) = crate::ui::dialog::confirm::build(&preview);
            if prog.exec_view_focused(view, save) != Command::OK {
                return; // cancel: keep editing the create form.
            }
            let mut st = state.borrow_mut();
            st.pending_password = None; // cleartext consumed
            let supports_txn = st.server_supports_txn;
            let crate::ui::state::UiState {
                worker, write_flow, ..
            } = &mut *st;
            if let Some(w) = worker.as_ref() {
                match companion {
                    Some(c) if supports_txn => {
                        // Atomic: companion first, primary last; re-read the primary.
                        let _ = write_flow.submit_create_atomic(
                            w,
                            vec![(c.dn, c.attrs), (dn.clone(), attrs)],
                            &dn,
                            false,
                        );
                    }
                    Some(c) => {
                        // Sequential fallback: companion first, then primary.
                        let _ = write_flow
                            .submit_create_with_companion(w, &c.dn, c.attrs, &dn, attrs, false);
                    }
                    None => {
                        let _ = write_flow.submit_create(w, &dn, attrs, false);
                    }
                }
            }
        }
    }
}

/// Reset every field's edited values back to baseline (drop unsaved edits).
fn discard_edits(state: &Shared) {
    let mut st = state.borrow_mut();
    if let Some(form) = st.edit_form.as_mut() {
        for f in &mut form.fields {
            f.values = f.baseline.clone();
        }
    }
    st.form_needs_render = true;
}

/// # Do not mutate `r` in place — it is shared with the sibling factories
///
/// `Program::new` hands the SAME `extent` value to `init_desktop`,
/// `init_status_line` and `init_menu_bar` in turn. Each is reached through an
/// `impl FnOnce(Rect)` generic parameter, and under `opt-level >= 1` rustc
/// (reproduced on 1.93.1 / 1.95.0 / 1.96.0) fails to re-materialise the by-value
/// argument for the second and third call: whatever the *previous* factory wrote
/// into its own copy is what the next one receives. Mutating `r` here therefore
/// corrupted the status line's rect — it was born at `h-2..h-1` instead of
/// `h-1..h`, which is the release-build-only "footer one row too high, last
/// terminal row dead" bug. Debug builds were unaffected, which is why it only
/// ever showed on deployed binaries.
///
/// Building a fresh `Rect` instead of assigning through `r` keeps the shared
/// slot pristine and sidesteps the miscompilation. Keep it that way in all three
/// factories; `cargo test --release` (NOT the default debug `cargo test`) is what
/// catches a regression, via `main_window_is_not_shifted_onto_the_footer`.
fn init_desktop(r: Rect, state: Shared) -> Option<Box<dyn View>> {
    // Fresh Rect, one row below the menu bar and one row above the status line.
    let r = Rect::new(r.a.x, r.a.y + 1, r.b.x, r.b.y - 1);
    let mut desktop = Desktop::new(r, |br| Some(Desktop::init_background(br)));

    // The window is a desktop CHILD, so its bounds are in desktop-LOCAL
    // coordinates (relative to the desktop's own origin at screen row `r.a.y`),
    // NOT screen-absolute. The desktop's local extent is `(0, 0, width, height)`.
    // Reusing the absolute `r.a.y` / `r.b.y` here treated row 1 as a local offset,
    // shifting the whole window one row down: a blank row appeared under the menu
    // and the window's bottom edge landed on the footer row. Build the rect in
    // local space — fill the desktop, inset one column left/right (the former
    // horizontal inset) — so it lines up before the pump flips it to fullscreen.
    let win_w = r.b.x - r.a.x;
    let win_h = r.b.y - r.a.y;
    let win_rect = Rect::new(1, 0, win_w - 1, win_h);
    let mut win = Window::new(win_rect, Some("edaptor".to_string()), 1);
    // No drop shadow: as a desktop-filling frameless window it has nothing to cast
    // onto, and the shadow would otherwise paint a one-cell strip over the desktop
    // background along the right and bottom edges.
    win.state_mut().state.shadow = false;
    let ext = win.state().get_extent();
    let interior = Rect::new(1, 1, ext.b.x - 1, ext.b.y - 1);
    let width = (interior.b.x - interior.a.x).max(8) as usize;

    // Build the branch tree and record the DFS DN map.
    // Take the immutable borrow, destructure the result, DROP borrow, then mutate.
    let (root, dn_map) = {
        let st = state.borrow();
        build_branch_nodes(&st, width / 3)
    }; // borrow dropped here
    state.borrow_mut().branch_dns = dn_map;

    let tree: Box<dyn View> = Box::new(TreePane::new(interior, root, state.clone()));
    let leaf: Box<dyn View> = Box::new(LeafPane::new(interior, state.clone()));
    let form: Box<dyn View> = Box::new(FormPane::new(interior, state.clone()));

    // Left column: the branch tree (top) stacked over the selected branch's
    // members (bottom); the form fills the right column. A nested rows-splitter
    // inside the outer cols-splitter — `.joined()` on the outer cascades to it.
    let left: Box<dyn View> = Box::new(
        Splitter::rows()
            .pane(tree, Constraints::flex().min(3))
            .pane(leaf, Constraints::flex().min(3)),
    );

    // Split the width one-third / two-thirds: the left column (tree + members)
    // takes a single share, the form takes two — so the entry editor gets the
    // larger 2/3 of the horizontal axis.
    let split = Splitter::cols()
        .pane(left, Constraints::weight(1).min(16))
        .pane(form, Constraints::weight(2).min(20))
        .joined();

    let split_id = win.insert_child(Box::new(split));
    if let Some(v) = win.child_mut(split_id) {
        // The splitter's grow_mode defaults to { hi_x, hi_y }, so its bottom-right
        // tracks the window when the pump flips it to frameless fullscreen.
        v.change_bounds(interior);
    }
    win.insert_child(Box::new(PumpView::new(state.clone())));

    desktop.insert_view(Box::new(win));
    Some(Box::new(desktop))
}

pub(crate) fn build_program(backend: Box<dyn tv::Backend>, state: Shared) -> Program {
    let s = state.clone();
    let status_state = state;
    Program::new(
        backend,
        Box::new(SystemClock::new()),
        crate::ui::theme::edaptor_theme(),
        move |r| init_desktop(r, s.clone()),
        move |r| init_status_line(r, status_state.clone()),
        init_menu_bar,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form::validate::ValidationError;
    use crate::workflows::save::PrepareSave;

    /// An autonumber scan that cannot be submitted (here: no worker) must not
    /// leave `‹allocating…›` in the field forever: the placeholder goes and the
    /// status line says why.
    #[test]
    fn open_create_clears_the_placeholder_when_the_scan_cannot_start() {
        use crate::ui::state::UiState;
        use crate::workflows::structure::Structure;
        let cfg: crate::config::Config = toml::from_str(
            "[server]\nuri = \"ldap://x\"\nbase_dn = \"dc=x\"\n[auth]\nbind_dn = \"cn=a\"\n\
             [[profile]]\nname = \"user\"\nobject_classes = [\"inetOrgPerson\", \"posixAccount\"]\n\
             search_base = \"ou=p,dc=x\"\n[profile.defaults]\nuidNumber = \"{next:1000-2000}\"\n",
        )
        .unwrap();
        let mut st = UiState::new_for_test(
            Structure::build("dc=x", vec![]),
            crate::detect::fixtures::schema(),
            "dc=x".into(),
            Vec::new(),
            Vec::new(),
        );
        st.profiles = cfg.profiles.clone();
        let state: Shared = std::rc::Rc::new(std::cell::RefCell::new(st));

        open_create(&state, 0, "ou=p,dc=x");

        let st = state.borrow();
        let uid = st
            .edit_form
            .as_ref()
            .unwrap()
            .fields
            .iter()
            .find(|f| f.label == "uidNumber")
            .expect("uidNumber on the form");
        assert!(uid.values.iter().all(|v| v.is_empty()), "{:?}", uid.values);
        assert_eq!(st.status, "Could not allocate uidNumber: not connected");
    }

    /// Guard "Stay" on a Branch target marks the tree for rebuild (its highlight
    /// re-resolves to `current_branch` via `branch_highlight_plan`) and drops the
    /// guard target.
    #[test]
    fn guard_stay_marks_the_tree_dirty_and_clears_the_target() {
        use crate::ldap::worker::RawSubschema;
        use crate::schema::SchemaModel;
        use crate::ui::state::UiState;
        use crate::workflows::structure::Structure;
        let structure = Structure::build("dc=x", vec![]);
        let schema = SchemaModel::from_raw(&RawSubschema::default());
        let mut st =
            UiState::new_for_test(structure, schema, "dc=x".into(), Vec::new(), Vec::new());
        st.branch_dns = vec!["dc=x".into(), "ou=p,dc=x".into(), "ou=q,dc=x".into()];
        st.current_branch = Some("ou=p,dc=x".into());
        let target = Some(GuardTarget::Branch("ou=q,dc=x".into()));
        st.guard_target = target.clone();

        apply_guard_stay(&mut st, &target);

        assert!(
            st.tree_dirty,
            "the tree re-resolves its highlight on rebuild"
        );
        assert!(!st.list_dirty, "the entry list is not disturbed");
        assert_eq!(st.guard_target, None, "the abandoned target is dropped");
    }

    /// Guard "Stay" on a Leaf target marks the entry list for rebuild instead
    /// (its highlight re-resolves via `leaf_highlight_plan`).
    #[test]
    fn guard_stay_marks_the_list_dirty_for_a_leaf_target() {
        use crate::ldap::worker::RawSubschema;
        use crate::schema::SchemaModel;
        use crate::ui::state::UiState;
        use crate::workflows::structure::Structure;
        let structure = Structure::build("dc=x", vec![]);
        let schema = SchemaModel::from_raw(&RawSubschema::default());
        let mut st =
            UiState::new_for_test(structure, schema, "dc=x".into(), Vec::new(), Vec::new());
        let target = Some(GuardTarget::Leaf("cn=a,ou=p,dc=x".into(), vec![]));
        st.guard_target = target.clone();

        apply_guard_stay(&mut st, &target);

        assert!(
            st.list_dirty,
            "the entry list re-resolves its highlight on rebuild"
        );
        assert!(!st.tree_dirty, "the tree is not disturbed");
        assert_eq!(st.guard_target, None, "the abandoned target is dropped");
    }

    #[test]
    fn cancelled_guard_save_snaps_highlight_back() {
        // The guard→Save path that does NOT submit must request a rebuild (so the
        // highlight re-resolves onto the pinned form's row) and clear the stashed
        // nav targets (like Stay).
        use crate::ldap::worker::RawSubschema;
        use crate::schema::SchemaModel;
        use crate::ui::state::UiState;
        use crate::workflows::structure::{Structure, StructureInput};
        use std::collections::BTreeMap;

        let inputs = vec![
            StructureInput {
                dn: "dc=x".into(),
                cn: None,
                description: None,
                object_classes: vec![],
                attrs: BTreeMap::new(),
            },
            StructureInput {
                dn: "ou=p,dc=x".into(),
                cn: None,
                description: None,
                object_classes: vec![],
                attrs: BTreeMap::new(),
            },
            StructureInput {
                dn: "cn=a,ou=p,dc=x".into(),
                cn: Some("a".into()),
                description: None,
                object_classes: vec![],
                attrs: BTreeMap::new(),
            },
        ];
        let structure = Structure::build("dc=x", inputs);
        let schema = SchemaModel::from_raw(&RawSubschema::default());
        let mut st =
            UiState::new_for_test(structure, schema, "dc=x".into(), Vec::new(), Vec::new());
        st.current_branch = Some("ou=p,dc=x".into());
        st.current_leaf = Some("cn=a,ou=p,dc=x".into());
        st.guard_target = Some(crate::ui::state::GuardTarget::Leaf(
            "cn=b,ou=p,dc=x".into(),
            vec![],
        ));
        st.pending_nav = Some(("cn=b,ou=p,dc=x".into(), vec![]));

        apply_cancelled_guard_save(&mut st);

        assert!(
            st.list_dirty,
            "a rebuild is requested so the pane re-resolves the highlight"
        );
        assert_eq!(
            st.leaf_highlight_plan(),
            crate::ui::state::HighlightPlan::Pin("cn=a,ou=p,dc=x".to_string()),
            "the rebuild will pin the highlight back onto the pinned form's entry"
        );
        assert!(st.guard_target.is_none());
        assert!(st.pending_nav.is_none());
    }

    /// Fix 1 TDD (RED→GREEN): strip_sentinel_from_attrs removes the sentinel
    /// from staged password attrs and leaves real values and other attrs untouched.
    #[test]
    fn strip_sentinel_removes_only_staged_sentinel_attrs() {
        use crate::workflows::write_flow::STAGED_PASSWORD_SENTINEL;
        use std::collections::BTreeMap;

        let mut attrs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        attrs.insert(
            "userPassword".into(),
            vec![STAGED_PASSWORD_SENTINEL.to_string()],
        );
        attrs.insert("cn".into(), vec!["Alice".into()]);

        strip_sentinel_from_attrs(&mut attrs, &["userPassword".to_string()]);

        assert!(
            !attrs.contains_key("userPassword"),
            "sentinel attr must be stripped from attrs"
        );
        assert_eq!(
            attrs.get("cn"),
            Some(&vec!["Alice".into()]),
            "cn must be untouched"
        );
    }

    /// Fix 1 TDD: a real password value (not the sentinel) must never be stripped.
    #[test]
    fn strip_sentinel_preserves_real_password_value() {
        use std::collections::BTreeMap;

        let mut attrs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        attrs.insert("userPassword".into(), vec!["{SSHA}realhash".to_string()]);

        strip_sentinel_from_attrs(&mut attrs, &["userPassword".to_string()]);

        assert!(
            attrs.contains_key("userPassword"),
            "real hash must not be stripped"
        );
        assert_eq!(
            attrs.get("userPassword"),
            Some(&vec!["{SSHA}realhash".to_string()])
        );
    }

    /// `[server] read_only = true` (or an anonymous bind) refuses every write
    /// command with a status line; a writable session lets them all through.
    #[test]
    fn read_only_refuses_the_write_commands() {
        for cmd in [SAVE, CREATE, STARTUP, COPY, ACTIVATE] {
            assert!(read_only_refusal(cmd, true).is_some(), "{cmd:?} refused");
            assert_eq!(read_only_refusal(cmd, false), None, "{cmd:?} allowed");
        }
        for cmd in [RELOAD, CANCEL_EDIT, REQUEST_QUIT, SHOW_ERROR, GUARD_NAV] {
            assert_eq!(read_only_refusal(cmd, true), None, "{cmd:?} allowed");
        }
    }

    #[test]
    fn save_flow_action_classifies_prepare() {
        assert!(matches!(
            save_flow_action(&PrepareSave::NoChanges),
            SaveAction::Status(_)
        ));
        assert!(matches!(
            save_flow_action(&PrepareSave::Invalid(vec![ValidationError::MissingMust(
                "cn".into()
            )])),
            SaveAction::Error(_)
        ));
        assert!(matches!(
            save_flow_action(&PrepareSave::DiffError("bad".into())),
            SaveAction::Error(_)
        ));
        let ready = PrepareSave::Ready {
            plan: crate::form::validate::SavePlan::Nothing,
            dn: "d".into(),
            ldif: "L".into(),
        };
        assert!(matches!(save_flow_action(&ready), SaveAction::Confirm(_)));
    }

    /// Re-create submits the form's CURRENT values at the vanished DN. Empty
    /// fields are dropped: LDAP rejects an attribute with no values.
    #[test]
    fn recreate_attrs_take_the_forms_current_values() {
        use crate::schema::FieldKind;
        use crate::workflows::edit_form::{EditField, EditForm, FormMode};
        use crate::workflows::form_model::WidgetSpec;

        let cn = EditField {
            label: "cn".into(),
            must: true,
            editable: true,
            multi: false,
            secret: false,
            ordered: false,
            orphaned: false,
            kind: FieldKind::Text,
            widget: WidgetSpec::ReadOnlyText,
            widget_binding: None,
            values: vec!["alice".to_string()],
            baseline: vec!["alice".to_string()],
        };
        let empty = EditField {
            label: "description".into(),
            must: false,
            editable: true,
            multi: false,
            secret: false,
            ordered: false,
            orphaned: false,
            kind: FieldKind::Text,
            widget: WidgetSpec::ReadOnlyText,
            widget_binding: None,
            values: vec![],
            baseline: vec![],
        };
        let form = EditForm {
            dn: "cn=alice,ou=p,dc=x".to_string(),
            mode: FormMode::Edit,
            object_classes: vec![],
            fields: vec![cn, empty],
            baseline_csn: None,
        };
        let attrs = recreate_attrs(&form);
        assert_eq!(attrs.get("cn"), Some(&vec!["alice".to_string()]));
        assert!(
            !attrs.contains_key("description"),
            "an empty attribute must not be sent"
        );
    }

    /// The 80×24 headless screen rows (index 0 = menu row) of a freshly built
    /// program, pumped a few times WITH events queued so no idle pass fires — i.e.
    /// the pre-fullscreen bordered window the base `win_rect` governs.
    #[cfg(test)]
    fn bordered_screen_rows() -> Vec<String> {
        use crate::ldap::worker::RawSubschema;
        use crate::schema::SchemaModel;
        use crate::ui::state::UiState;
        use crate::workflows::structure::Structure;
        let structure = Structure::build("dc=x", vec![]);
        let schema = SchemaModel::from_raw(&RawSubschema::default());
        let st = UiState::new_for_test(structure, schema, "dc=x".into(), Vec::new(), Vec::new());
        let shared: Shared = std::rc::Rc::new(std::cell::RefCell::new(st));

        let (backend, handle) = tv::HeadlessBackend::new(80, 24);
        let mut prog = build_program(Box::new(backend), shared);
        // Keep the event queue non-empty every pass so no idle pass fires the pump's
        // fullscreen timer: this pins the bordered layout the base win_rect drives.
        for _ in 0..5 {
            handle.push_event(tv::Event::KeyDown(tv::KeyEvent::from(tv::Key::F(9))));
            prog.pump_once();
        }
        // Extract the `text:` block of the snapshot: 24 rows each framed by `|…|`.
        handle
            .snapshot()
            .lines()
            .skip_while(|l| *l != "text:")
            .skip(1)
            .take_while(|l| l.starts_with('|'))
            .map(|l| l.trim_start_matches('|').trim_end_matches('|').to_string())
            .collect()
    }

    /// Regression: the main window must sit in desktop-LOCAL coordinates. A
    /// screen-absolute `win_rect` shifted it one row down — leaving a blank
    /// desktop row under the menu and pushing the window's bottom border onto the
    /// footer row. Assert the window frame starts on row 1 (right under the menu)
    /// and the footer alone occupies the last row.
    #[test]
    fn main_window_is_not_shifted_onto_the_footer() {
        let rows = bordered_screen_rows();
        assert_eq!(rows.len(), 24, "80x24 screen has 24 text rows");

        // Row 0 is the menu bar.
        assert!(
            rows[0].contains("File"),
            "row 0 is the menu bar: {:?}",
            rows[0]
        );

        // Row 1 must be the window's top border (frame glyphs), NOT a blank desktop
        // row. Before the fix this row was all background (`░`) + spaces.
        assert!(
            rows[1].contains('═') || rows[1].contains("edaptor"),
            "row 1 must be the window top border, not a blank gap under the menu: {:?}",
            rows[1]
        );

        // The last row is the footer/status line, and it must not be overlaid by
        // the window's bottom border — no box-drawing frame glyphs on it.
        let footer = &rows[23];
        assert!(
            footer.contains("Alt-N"),
            "last row is the status line: {:?}",
            footer
        );
        assert!(
            !footer.contains('═') && !footer.contains('┘') && !footer.contains('╝'),
            "the window bottom border must not overlap the footer row: {:?}",
            footer
        );

        // The window's bottom border lives on the second-to-last row instead.
        assert!(
            rows[22].contains('┘') || rows[22].contains('═'),
            "row 22 holds the window bottom border: {:?}",
            rows[22]
        );
    }
}
