# Delete an entry (Alt+D) — design

Status: approved by the maintainer 2026-12-15 (including decisions 1 and 2 below).
Branch: `feat/delete-entry` (stacked on `fix/alt-c-alt-d`, PR #57).

## Trigger and preconditions

- **Alt+D**, also **File → Delete** (menu) and `Alt-D Delete` in the status-line
  items. New command `DELETE_ENTRY` (`edaptor.delete_entry`) in `src/ui/mod.rs`,
  dispatched in `src/ui/app.rs::dispatch` like `COPY` / `CANCEL_EDIT`.
- Acts on the entry open in the form (`edit_form` in `FormMode::Edit`).
- Refused with a status-line message (no dialog) when:
  - no entry is open → `Select an entry to delete.`
  - the form is a create form → `This entry is not saved yet; Alt+C discards it.`
  - the form is dirty → `Save (Alt+S) or cancel (Alt+C) your changes first.`
  - the session is read-only (`UiState::read_only`) → `Read-only session: cannot delete.`

## Gathering what the delete touches (before the dialog)

1. **Referencing groups (decision 2: remove the references).** Find every entry
   that points at the entry being deleted through a configured membership
   attribute. Derive the attributes from `resolved_widgets` (picker / membership
   widgets, `src/config/widget.rs`): a DN-stored list (e.g. `member`,
   `uniqueMember`) references the entry's DN; a scalar-stored list
   (`store_attr`, e.g. `memberUid` storing `uid`) references the entry's value
   of that store attribute. Only widgets whose candidate scope could contain this
   entry matter (its object classes match the candidate's classes); when in
   doubt include the attribute — an equality search that finds nothing costs
   nothing. Do one blocking subtree search under `base_dn` with an OR filter
   (values escaped per RFC 4515 — check for an existing escape helper first),
   returning DN + the matched attributes. `fetch_group_members_for_must` /
   `fetch_group_csns` in `src/workflows/write_flow.rs` show the blocking
   `worker.request` pattern.
   - The `memberOf` view is *not* a reference to clean: it lives on the deleted
     entry itself. Fan-out (`membership` kind, `via`) relations are handled by
     the same rule: the holder group carries the DN in its `member`.
2. **Companion (decision 1: offer to delete it).** If the entry's profile has a
   `companion` (`CompanionSpec`, `src/config/mod.rs`; built for create in
   `src/workflows/create.rs::CompanionAdd`), compute the companion DN the same
   way create does from the entry's current values, and read it (blocking). If it
   exists, offer it in the dialog. The checkbox is **on by default only if the
   companion has no members other than the entry itself** (e.g. its `memberUid`
   holds only this user's uid, or its `member` only this DN, or it has none);
   otherwise off, and the dialog says it still has other members.
   - The companion group itself is also a "referencing group" candidate for
     step 1 when it lists the user; if it is deleted, it must not also get a
     modify.

## Confirm dialog (`src/ui/dialog/`, new module, like `conflict.rs` / `vanished.rs`)

- Title `Delete entry`. Body: the DN, then `This cannot be undone.`
- If references were found: `It is also removed from:` + the list of group DNs
  (or labels) with the attribute, scrolled/truncated sensibly (`… and N more`).
- If a companion exists: a checkbox `Also delete the companion group <dn>`
  (default per above; note `(it has other members)` when off by default).
- Buttons **Delete** and **Cancel**; **Cancel is the default** and has focus.
  Esc = Cancel.

## Executing

- One logical change, in this order: modify each referencing group (Delete the
  specific value(s) from the attribute), delete the companion (if ticked), delete
  the entry. Use an LDAP transaction when `server_supports_txn` (see how
  `submit_combined` / `submit_create_atomic` use it), else sequentially with the
  entry delete last, so a failure never leaves a deleted user with groups still
  pointing at it.
- The entry's delete asserts its `entryCSN` (`baseline_csn`, `Request::Delete {
  assert_csn }`): a concurrent change makes it fail into the existing conflict
  path (`WriteOutcome::Conflict`) — for delete, the conflict dialog's "Overwrite"
  is not offered or means "delete anyway"; pick the simplest correct handling and
  say which in the commit message.
- A non-leaf entry fails with rc 66; the existing human message ("Operation not
  allowed on non-leaf entry (it still has children)") goes to the error modal.
  Never delete a subtree.
- New `WriteOutcome` variant(s) as needed (e.g. `Deleted { dn }`).

## After success

- Status `Deleted <dn>.` (plus `, and N group references` / companion when
  applicable).
- Clear the form (`edit_form = None`, `current_leaf = None`), reload the
  structure (`reload_structure` or the adopt path) so tree and list drop the
  entry; the list then follows to its first entry (see `leaf_highlight_plan`).
  Containers that lose their last child behave as `docs/src/usage/crud.md`
  "Deleting an entry" used to describe (recognised container classes stay in the
  tree) — verify that this is what the structure rebuild already does.

## Docs and changelog

- `docs/src/usage/crud.md`: replace "eDAPtor cannot delete entries yet" with the
  real flow; fix the page intro ("Deleting is not supported yet").
- `docs/src/usage/three-pane.md` status-line list, `getting-started/quick-start.md`
  key list: add Alt+D.
- `CHANGES.md` `### New`: one entry for Delete (what the user sees: confirm,
  references removed, companion offer). Replace the `### Fixed` Alt+D-docs entry
  added on `fix/alt-c-alt-d` only if it would now be misleading.
