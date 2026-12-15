# Creating, Editing, Renaming, Deleting

All four operations happen in the [three-pane TUI](three-pane.md). Creating,
editing and renaming end the same way: eDAPtor computes the exact change, shows
you an LDIF preview, and only then applies it. Deleting asks for confirmation in
a dialog of its own. The mechanics of the final step are described under
[Change Flow](../concepts/change-flow.md); this page walks the flows that lead
into it.

## Editing an entry

Select an entry in the **Entries** pane to load it into the **Entry** form. The
form is generated from the entry's `objectClass` definitions in the live schema,
so every editable attribute appears with the right cardinality and the
read-only / system attributes are shown but not editable.

1. Focus the form pane (`Tab` until the **Entry** pane has the double border).
2. Move between fields with `↑↓`. The **bottom status line** shows
   context-sensitive editing hints for the focused field.
3. **Single-value text fields** — type directly into the field.
4. **Multi-value free-text and ordered fields** — the field renders as an inline
   bulleted list; type, use **Enter** to add an item, **Backspace** to remove
   characters (and empty items), **↑/↓** to move between items, and
   **Ctrl+↑/↓** (or the `≡` handle via **←** at offset 0) to reorder ordered
   fields. See [Inline multi-value editing](../configuration/widgets.md#inline-multi-value-editing)
   for the full key reference.
5. **Object-class, membership, picker, choice, and password fields** — the
   field shows a read-only block (`<not set>` if empty, `*****` for passwords)
   that highlights as a whole when focused. Press any action key (or **Enter**)
   to open the field's editor modal.
6. As soon as a value differs from what was read, the form is **dirty**: a `*`
   appears next to the DN in the status line.
7. Press **`Alt+S`** to save. eDAPtor diffs your edits against the original
   entry, builds the change, shows the LDIF preview, and applies it on
   confirmation. If nothing actually changed, it reports that instead of writing.
8. Press **`Alt+C`** to cancel. The form drops your edits and reads the entry
   from the server again, so it shows the directory's current values. In a
   new-entry form, **`Alt+C`** closes the form without writing anything.

### Changing objectClasses

The `objectClass` field opens a schema-seeded **two-column editor** (the shared
*Shuttle* view): active (current) classes on the left, available classes on the
right. Highlight an available class and press **Insert** to move it into the
active set; highlight an active class and press **Delete** to remove it. **Enter**
while a list holds focus does the same move (toward the active set from the
available list, out of it from the active list). The same actions are available
as on-screen **[Add]** / **[Remove]** buttons (also reachable with **Alt+A** /
**Alt+R**). Each column shows a scroll bar when its list overflows. **Tab** /
**Shift-Tab** move focus between the two lists and the buttons; the arrow keys
drive whichever list is focused. Typing while the available list is focused
filters it in place (incremental find; Backspace widens, Esc clears); moving a
class in or out clears the search of the list it left. STRUCTURAL
classes that were already on the entry are shown locked (marked `*`) and cannot
be removed; a structural class you add during this edit can still be removed
again. A structural class that is not on the chain of the active ones (for
example `account` next to `person`) is refused, and the line under the columns
says why. Press the **OK** button to confirm, or the **Cancel** button to close the
editor without committing. The form immediately
updates: new MUST/MAY fields appear for
added classes, and any attribute no longer permitted by the remaining classes is
shown **crossed out** (it will be deleted on save). Press **Alt+C** in the form
to discard all objectClass changes and revert to the server state. See
[objectClass Editor](../configuration/widgets.md#objectclass-editor-auto-injected)
for full details.

### The dirty-guard

If you try to navigate away from — or quit while — a form has unsaved edits,
eDAPtor does not silently discard them. It opens a guard overlay
(*"This entry has unsaved edits. Save them before moving on?"*) offering
**Save**, **Discard**, or **Cancel**:

- **Save** runs the normal save flow, then completes the move (or the quit).
- **Discard** drops the edits and completes the move.
- **Cancel** stays on the entry so you can keep editing.

The guard fires when you change the selected entry, move focus off the form
pane, or quit (`Alt+X`).

## Creating an entry

Press **`Alt+N`** in the **Entries** pane to create a new entry under the
currently selected branch.

1. A **profile chooser** overlay lists the entry profiles from your config
   (`user`, `group`, …). Pick one with `↑↓` and `↵` (or `Esc` to cancel).
2. eDAPtor builds an empty form for that profile, pre-filling its
   [defaults](../configuration/defaults.md): literal values, templated values
   such as `homeDirectory = "/home/{uid}"`, and auto-numbered values such as
   `uidNumber = "{next:10000-60000}"`. Defaults only fill **empty** fields — once
   you type a value into a field, the default never overwrites it.
3. Fill in the remaining fields (the form title reads `New entry`).
4. Press **`Alt+S`**. The change is an LDIF *add*; review the preview and confirm
   to create the entry. The new entry appears in the **Entries** pane, and if its
   parent was not already recognized as a container (i.e. not one of
   `organizationalUnit`/`organization`/`dcObject`/`domain`/`container`, and had no
   other children), gaining its first child now promotes the parent into the
   **DIT** tree.

### Where a new entry is created

New entries land in the container that matches the chosen profile. If you press **New**
while the tree is focused on a branch *above* that profile's `search_base` (for example
at the directory root), eDAPtor cannot tell whether you meant "here" or "in the
profile's home OU", so it asks with a **Create where?** prompt:

- **Here — `<current branch>`** creates the entry where the tree is focused.
- **In `<search_base>`** creates it in the profile's home OU.

Standing on the profile's `search_base` (or inside it) skips the prompt and creates the
entry there directly.

### Launching into a create form from the command line

`edaptor tui-create <profile>` opens the TUI directly on a new-entry form for the named
profile, skipping the browse-and-navigate step:

    edaptor tui-create Users

- `<profile>` is matched case-insensitively against the configured and detected
  profile names (for example `user-people`). Omit it to be shown a profile
  chooser at launch. The chooser hides detected organizational-unit and domain
  profiles unless `--container` is exactly their container. An unknown name
  prints the list of valid names and exits before the TUI starts.
- `--container <DN>` overrides where the new object is created; by default it lands in
  the profile's `search_base`.

The form, defaults, autonumber, password entry, confirmation and write are exactly the
interactive create flow — `tui-create` only chooses which form opens.


## Copying an entry

Press **`Alt+K`** (or **File → Copy**) while an entry is open in the form to
start a new entry from it. The copy opens as a create form in the same container
as the original. Nothing is written until you save it.

The copy keeps the original's object classes and attribute values (a group's
members, a user's shell and groups, …), except:

- the name: the RDN value (for example the `cn` of a group) is empty, so you type
  the new one;
- attributes whose profile default is not a fixed value: `{next:…}` numbers such
  as `uidNumber` / `gidNumber` are allocated afresh, `{auto:sambaSID}` is
  computed again, and `{attr}` templates such as `homeDirectory = "/home/{uid}"`
  follow the new values;
- passwords, read-only and server-maintained attributes (for example `memberOf`).

Copy works for any entry. An entry that matches no profile is copied without
defaults: every value except the name is taken over as it is. Save or discard
unsaved edits before you copy an entry.

## Renaming (ModRdn)

eDAPtor has no separate "rename" command — a rename is just an edit of the
entry's **naming attribute** (its RDN attribute, e.g. `uid` for a user or `cn`
for a group):

1. Edit the value of the naming attribute in the form and press **`Alt+S`**.
2. eDAPtor detects that the value naming the entry has changed and emits a
   **ModRdn** (rename) operation instead of a plain modify. If you also changed
   other attributes in the same save, the rename is applied first, then the
   modifications.
3. The LDIF preview shows the rename explicitly before you confirm.

Adding an *extra* value to a multi-valued naming attribute (without removing the
one that currently names the entry) is treated as an ordinary modify, not a
rename.

## Deleting an entry

Press **`Alt+D`** (or **File → Delete**) to delete the entry open in the form.
The form must hold a saved entry without unsaved edits: save (**Alt+S**) or
cancel (**Alt+C**) your changes first; a new-entry form is closed with
**Alt+C** instead. In a read-only session Alt+D does nothing but say so.

1. eDAPtor looks for groups that list the entry. Which attributes it checks
   comes from the `picker` and `membership` widgets in your config: a group's
   `member` (or `uniqueMember`) that holds the entry's DN, a `memberUid` that
   holds its `uid`, and so on.
2. The **Delete entry** dialog shows the DN, *This cannot be undone.*, and the
   groups the entry is also removed from (the first eight, then *… and N more*).
3. If the entry's profile declares a [companion](../configuration/companion.md)
   (such as a user-private group) and it exists, the dialog offers **Also delete
   the companion group**. The box is ticked when the companion lists no members
   other than this entry; when it has other members it starts unticked and the
   dialog says *(it has other members)*.
4. **Cancel** is the default: **Enter** or **Esc** closes the dialog without
   deleting anything. Choose **Delete** (Tab to it, or press **D**) to go ahead.

eDAPtor removes the entry from each listed group, deletes the companion if it
was ticked, and deletes the entry last. When the server supports transactions
this is one change that either lands completely or not at all; otherwise the
steps run one after the other and stop at the first failure, and the error
names the steps that were already written.

The delete is refused, and nothing is deleted, when:

- another client changed the entry after eDAPtor read it. The entry is read
  again so you can look at it, and Alt+D deletes it once you are sure;
- the entry still has children (*Operation not allowed on non-leaf entry*).
  eDAPtor never deletes a subtree: delete the children first.

After a successful delete the status line says what went, for example
`Deleted uid=bob,ou=people,dc=example,dc=org and 2 group references.`, the
form is cleared and the **Entries** pane moves on to its first entry. A parent
that is a recognized container class (an OU, for example) stays in the **DIT**
tree even after losing its last child. A parent that was in the tree only
because it had children drops out of the tree and is listed as a plain entry in
its own parent's **Entries** pane.

All of create, edit, and rename funnel through the same
diff → ChangeSet → LDIF-preview → apply pipeline; see
[Change Flow](../concepts/change-flow.md) for the details and for how write
errors (such as `insufficientAccess`) are surfaced.
