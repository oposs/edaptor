# Changelog

All notable changes to eDAPtor are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/), and the project aims to follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### New

### Changed

### Fixed

## 1.11.0 - 2026-12-16

### New

- **Alt+D (File → Delete) deletes the entry open in the form, after a confirmation dialog that lists the groups it is also removed from.** Its `member`, `uniqueMember` or `memberUid` values in those groups are removed in the same change, and a companion such as a user-private group can be deleted along with it (ticked when nobody else is in it). An entry that still has children, or that another client changed after it was read, is not deleted.
- **Alt+C (File → Cancel edits) throws away unsaved changes in the entry form.** The entry is read from the server again, so edited values, added or removed object classes and the fields they brought in go back to what the directory holds. In a new-entry form, Alt+C closes the form without writing anything.

### Fixed

- **`read_only = true` in `[server]`, and an anonymous bind, did not make the session read-only.** Fields could be edited, and New, Copy, Save and Delete wrote to the directory. These actions and the field editors are now refused with a status-line message such as "Read-only session: cannot save."
- **The "Overwrite" and "Cancel" buttons of the "Entry changed" dialog did nothing, and Escape discarded the edits like "Reload".** Overwrite now saves your values in place of the values the other client stored, and Cancel and Escape keep the form as it was. The "Overwrite" button label is no longer cut to "Overwrit".
- **An empty container could not be opened from the entry list.** Its `‹self›` row stayed highlighted while the form kept showing the entry opened before. Enter or a double-click on a row in the entry list now opens it.
- **The "Entry changed" dialog listed `createTimestamp` and `modifyTimestamp` under "Conflicting attribute(s)"** although nobody had edited them. These server-maintained attributes are no longer reported as conflicts.

## 1.10.0 - 2026-12-15

### New

- **Copy an entry with Alt+K (File → Copy).** The open entry is copied into a new-entry form in the same container, with its object classes and values, such as a group's members. The name is left empty, `{next:…}` numbers are allocated afresh, computed and templated defaults are filled again, and passwords and read-only attributes are not copied. (#45)

### Changed

- **In the membership picker and the "Object classes" picker, the search text stayed in place after a row was moved with Enter, Insert, Delete or the Add/Remove buttons.** It had to be deleted by hand before the next name could be searched. The search of the list the row left is now cleared, so the full list shows again and the next name can be typed right away. (#44)

### Fixed

- **The terminal cursor stayed hidden after quitting eDAPtor.** The shell prompt had no visible cursor until `reset` or a new terminal. eDAPtor now shows the cursor again when it exits. (#46)
- **Escape on the objectClass row of a form opened the "Object classes" picker, and a following Enter added `account` to the entry.** Escape and keys held with Alt or Ctrl no longer open the picker. The picker refuses a structural class that is not on the chain of the entry's structural classes, puts it back in "Available" and says why under the columns. (#51)
- **In a new-entry form, classes added or removed in the "Object classes" picker were not saved.** The new entry was always written with the profile's classes. It is now written with the classes the picker shows. (#51)
- **In the "Select gidNumber" popup, a group picked with the mouse was not saved.** The input line kept the old number, so OK left the field at the old group. A click on a group, or a drag to it, now fills the input line, the same as the arrow keys do; a click on the group that is already highlighted picks it too. (#47)
- **When creating an entry, a profile or container picked by dragging the mouse was ignored.** The "New" dialogs kept the row that was highlighted before the drag. They now use the row the drag ends on.

## 1.9.0 - 2026-11-02
### New
- Releases now include a Windows on ARM archive, `edaptor-<version>-aarch64-pc-windows-msvc.zip`.

### Changed
- The Homebrew bottle is built for Apple Silicon only. On an Intel Mac, `brew install edaptor` installs from the release archive and needs Command Line Tools that match the installed macOS.

## 1.8.2 - 2026-11-02
### Fixed
- **On a create form, `sambaSID` kept the value computed from the suggested `uidNumber` after `uidNumber` was changed by hand.** Two users created this way got the same `sambaSID`. An auto-filled `sambaSID` now follows every `uidNumber` change; a value typed into the field, or a field emptied by hand, is left as it is.

## 1.8.1 - 2026-10-27
### Fixed
- **Schema definitions with an `X-ORIGIN` tag (or any other `X-` tag besides `X-ORDERED`) were ignored.** eDAPtor treated such an attribute or object class as unknown, so its field type, single-value rule and read-only state were lost. OpenLDAP 2.4's memberof overlay tags `memberOf` this way, and 389 Directory Server tags every definition.
- **User forms on OpenLDAP 2.4 servers did not show the `memberOf` field**, although the memberof overlay sets it. The 2.4 overlay marks `memberOf` as an operational attribute, which the server sends only on request; eDAPtor now requests every operational attribute a profile names in `show` or as a widget, and shows it read-only (or with its configured widget, such as `membership`). The check that detects changes made by another client while you edit requests the same attributes, so such a field is not reported as changed by someone else.

## 1.8.0 - 2026-10-09
### New
- **eDAPtor works out users, groups and their rules from the directory.** A config with only `[server]` and `[auth]` can now browse, edit and create entries: at startup eDAPtor samples each container and detects object classes, naming, the fields a form shows (for user accounts, the name fields first, then the password field), defaults such as `homeDirectory = "/home/{uid}"`, a login-shell list that adds the shells users already have (such as `/bin/tcsh`) to the built-in ones, user-private groups that list their user as `memberUid`, pickers and free `uidNumber`/`gidNumber` ranges. Startup prints `detecting profiles…` and can take up to 10 seconds longer on a slow server; if detection fails or leaves containers unsampled, a widget whose `candidate` names a detected profile is left out, with a `warning:` line and a note in the status line.
- **`edaptor profiles` prints the profiles in effect as TOML you can paste into the config.** Each value carries a comment saying whether it was detected (with how many entries agree), assumed, or set by the config; `--detected-only` shows detection before the config is applied. Warnings and notes go to stderr, and no password values are ever printed.
- **A new, empty directory gets useradd-style defaults.** With no users yet, eDAPtor numbers users and groups from 10000 up (client machines use 1000 and up for their local users) and gives every new user a private group, placed in `ou=groups` when there is no group profile; no private group is assumed when users already under the profile's `search_base` show otherwise or when detection failed. `edaptor profiles` marks these values `# assumed`, and `suppress` removes them.
- **`edaptor tui-create <profile>` accepts detected profile names** such as `user-people`.
- **Startup prints a `warning:` line on stderr for each detection problem caused by the config,** such as a `[[profile]]` block that matches no detected profile or a `suppress` path that matches nothing. Routine notes about the sample, such as a container it could not read or a sample cut short, are summed up in one `note:` line; `edaptor profiles` lists them one by one. When detection fails or drops parts, the TUI's status line says so until the first key press or a click in a pane.
- **eDAPtor is available from Homebrew and as Debian and RPM packages.** `brew tap oposs/edaptor https://github.com/oposs/edaptor && brew install edaptor` works on macOS and Linux; `.deb` (amd64, arm64) and `.rpm` (x86_64, aarch64) packages are in the OETIKER+PARTNER registry at `gitea.oetiker.ch`. The installation guide has the commands.
- **`man edaptor` documents the command line.** The page ships in the Homebrew formula, in the packages and, except on Windows, in the release archives.
- **`edaptor --version` prints the version.**

### Changed
- **Detection is on for existing configs too and adds to hand-written profiles.** Creating a user may now also write a second entry, its user-private group, because a `[[profile]]` matching a detected profile receives the detected defaults, widgets and companion it does not set itself. Remove one part with `suppress = ["companion"]` (or only the private group's `memberUid` with `"companion.memberUid"`), a whole profile with `enabled = false`, or all detection with `[detect] enabled = false`; `edaptor profiles` shows what was added.
- **The profile chooser of `edaptor tui-create` hides detected organizational-unit and domain profiles** unless `--container` is exactly their container.
- **`edaptor passwd <user>` prints `detecting profiles…` on stderr and searches only profiles with a password field or a password-bearing object class.** A user whose private group has the same name no longer fails with "matches multiple entries".
- **Any profile that includes `sambaSamAccount` now looks up the Samba domain,** so the `sambaSID` field generates the SID without `[samba] domain_sid`; it stays off with `[detect] enabled = false`.
- **Profile names in widget `candidate` settings are matched without regard to case.** `candidate = "PosixGroup"` now finds the profile `posixgroup` instead of failing with `unknown candidate profile`.

### Fixed
- **Picking a login shell for a user whose shell is not in the list now saves the pick.** For a user with `/bin/tcsh`, choosing "Zsh" or "Disabled (nologin)" kept `/bin/tcsh`; the same held for any single-choice field with a value outside its options. An unchanged value outside the options is still kept as it is.
- **Saving a new entry while its `uidNumber` is still being allocated no longer writes the text `‹allocating…›` to the server.** The save is refused with `Still allocating uidNumber; save again in a moment.`, and fields filled from the number, such as `gidNumber = "{uidNumber}"` or the private group's `gidNumber`, stay empty until it arrives. If the allocation cannot start, the field is emptied and the status line says `Could not allocate uidNumber: …`.
- **The manual now describes `{next:MIN-MAX}` correctly.** It said the lowest
  unused number is picked; eDAPtor actually takes one above the highest number in
  range and never refills gaps. The page also notes that a `gidNumber` range sees
  the `gidNumber` of user accounts too.

## 1.7.0 - 2026-09-03

### New

- **Middle-mouse paste (X11 primary selection).** Middle-clicking a form field
  pastes the primary selection at the click point, and sweeping a selection with
  the left button publishes it — so the usual select-here, middle-click-there
  gesture now works between eDAPtor and the rest of the desktop.

  It needs a display: over SSH (and on illumos, built without the native
  clipboard) a middle click does nothing, and **shift+middle-click** is the
  fallback — that bypasses eDAPtor and lets the terminal paste on its own.

  **A masked field never publishes cleartext**, revealed or not: revealing a
  password is for reading it, not for handing it to another application. Pasting
  into a password field still works.
### Changed

### Fixed

## 1.6.1 - 2026-08-17

### Changed

- **Error messages carry the LDAP result code**, e.g. `Constraint violation
  (LDAP 19)`. It is the one searchable identifier for a failure, and it shows at a
  glance when a bare code is genuinely all the server sent.

- **The error dialog sizes itself to the message** instead of a fixed 60×12 box,
  so a message naming a DN and a reason is readable. Long values are wrapped, and
  a DN with nowhere to wrap is broken rather than allowed to run past the frame.

- **The test server provisions the `unique` overlay.** Its rules are filtered
  (`ldap:///?gidNumber?sub?(objectClass=posixGroup)`) so a user-private group may
  share its account's `gidNumber` while group gidNumbers stay unique — the
  unfiltered form blocks every companion create. `tests/live_unique_overlay.rs`
  pins both halves.
### Fixed

- **A failed write now says what went wrong.** When a server rejects a
  transactional create, it reports the result code at commit time with an *empty*
  diagnostic message — schema errors are checked up front and explain themselves,
  but overlay errors (`unique`, `ppolicy`, …) are deferred to the commit and their
  reason is never sent. The dialog therefore read `Constraint violation` and
  nothing else. eDAPtor now replays the rolled-back entries outside the
  transaction to recover the server's real explanation, and shows it with the DN
  of the entry that failed. The replay runs only after a rollback, stops at the
  first failure, removes whatever it created, and names anything it could not
  remove instead of leaving it behind silently.

## 1.6.0 - 2026-07-28

### New

- **Audit block in the entry form.** Below the attributes, separated by a blank
  line, the entry pane now shows the entry's server-maintained
  `createTimestamp`, `creatorsName`, `modifyTimestamp` and `modifiersName`,
  labelled `created` / `created by` / `modified` / `modified by`.
  They are read-only — reachable and copyable like any other read-only field,
  but never part of a save — and the timestamps are
  rendered in local time (`2026-07-28 13:03:22`) instead of the raw
  `20260728110322Z`. The block refreshes after each save. Entry reads now request
  these operational attributes explicitly; a server that does not return them
  simply shows no block.
### Changed

- **Multi-value blocks scroll sideways too.** A member list, an `objectClass`
  set or any inline multi-value editor whose values are wider than the cell can
  now be read to the end: `←`/`→` scroll a read-only block and `Home`/`End` jump
  to either edge, while the inline editor follows its caret. `◄`/`►` mark the
  hidden text, and the scroll resets to the left edge when focus lands on the
  field.

- **Every field in the entry form is now selectable**, editable or not. A
  read-only field takes focus, so its value can be scrolled (`◄`/`►` mark the
  hidden part), selected and copied with `Ctrl+C` — previously such fields were
  skipped by focus entirely, which made a value wider than its cell impossible to
  read to its end. Trying to *change* one pops a dialog naming the field and the
  reason (server-maintained, schema `NO-USER-MODIFICATION`, read-only session,
  …). `PageUp`/`PageDown` still page the whole form, so long forms stay quick to
  cross.

- **A truncated DN title says so.** When the entry pane is too narrow for the
  full DN, the title is cut at the end with a trailing `…` — previously a cut DN
  was indistinguishable from a short one.

### Fixed

- **A value wider than its cell now shows its start, not its end.** Long values
  (DNs, paths) were parked at their tail behind a `◄` marker, hiding the part
  that identifies them; they now read from the beginning.

## 1.5.3 - 2026-07-27

### New

- **illumos / OmniOS builds.** Releases now include an
  `x86_64-unknown-illumos` binary, so eDAPtor runs on illumos hosts such as
  OmniOS. The OS-native clipboard is not compiled in on that platform (its
  Wayland dependency does not build there); clipboard copy falls back to OSC 52,
  which is what works over ssh regardless.
### Changed

### Fixed

## 1.5.2 - 2026-07-27

### Fixed

- **The entry form pane now scrolls like a proper scroll container.** Scrolling a
  long form — especially one with a read-only block taller than the pane, such as
  a large group's member list — previously only worked with the arrow keys, and
  only by moving focus from field to field. Now the **mouse wheel**,
  **PageUp/PageDown**, and **dragging the scrollbar** move the viewport directly,
  independent of which field is focused, and the **scrollbar thumb** tracks the
  scroll position so it moves as you go. In particular, after scrolling to the
  bottom you can always scroll back up again (previously the keys were swallowed
  by whatever field focus had landed on — "no getting back up"). The scrollbar
  thumb no longer sits frozen while you page through a tall block.
- **Release builds no longer draw the footer one row too high, leaving the
  bottom terminal row dead.** Every released/deployed binary laid the whole UI
  out one row short: the status line landed on the second-to-last row and the
  entry form lost its bottom line. Builds run from `cargo run` were unaffected,
  which is why it only ever showed on installed binaries. The cause is a rustc
  miscompilation (reproduced on 1.93.1, 1.95.0 and 1.96.0, at every
  `opt-level >= 1`): `Program::new` passes the same screen extent by value to the
  desktop / status-line / menu-bar factory closures, and the optimiser does not
  re-materialise that argument between calls, so each factory saw whatever the
  previous one had written into its own copy. The three factories now derive a
  fresh `Rect` instead of mutating their parameter, which keeps the shared
  argument intact. `cargo test --release` reproduces the old failure.
## 1.5.1 - 2026-07-24

### Fixed

- **The main window no longer sits one row too low with its bottom edge overlaid
  by the footer.** The window's bounds were built in screen-absolute coordinates
  but applied as desktop-local ones, shifting the whole window down a row — a
  blank strip appeared under the menu bar and the window's bottom border landed on
  the status-line row. The window is now positioned in desktop-local space, so it
  lines up correctly.
- **Read-only fields at the top or bottom of a long entry form can now be
  scrolled into view.** Read-only fields cannot take focus, and the entry form's
  scroll follows the focused field — so a run of read-only fields *below* the
  last editable field (or *above* the first) used to be stranded off-screen on a
  form taller than the pane: the last field was never visible. Up/Down on the
  first/last editable field now walks the viewport through that read-only
  head/tail one line at a time before focus moves on, and the reveal stays put
  instead of snapping back.
## 1.5.0 - 2026-07-24

### Changed

- The password editor's New/Confirm fields now use tvision-rs's native masked
  field instead of eDAPtor's own hand-rolled masking. Behaviour for the operator
  is the same or better: typing and pasting a password are robust (the fixes
  below are now guaranteed by the framework, not a local mirror), and each field
  gains a **reveal eye** in its last column — hold Space or press-and-hold the
  eye with the mouse to peek at the password while editing.
- **The DIT browsing model now classifies containers by `objectClass`, not by
  whether they happen to have children.** Previously a container was defined as
  "an entry with ≥1 child", so an *empty* `organizationalUnit` vanished from the
  **DIT** tree (it showed up misfiled in the **Entries** pane instead), and a
  sub-OU that itself had children never appeared under its parent in the
  **Entries** pane (the one-level find skipped it too). eDAPtor now recognizes
  `organizationalUnit`, `organization`, `dcObject`, `domain` and `container`
  (case-insensitive) as containers regardless of child count, in addition to
  "has children". The **DIT** tree lists every container, including empty ones;
  the **Entries** pane lists all direct children — sub-containers alongside leaf
  entries — with sub-containers marked with a `▸ ` prefix so they read distinct
  from plain entries. Selecting a sub-container row opens its own entry in the
  form for editing, exactly like the existing `‹self›` row.
### Fixed

- Pasting into a multi-value field (e.g. `givenName`) now works. The inline
  multi-value editor is eDAPtor's own view rather than a plain input line, and it
  was silently dropping the terminal's bracketed-paste event; it now inserts the
  pasted text at the cursor, with each pasted line starting a new value.
- **Security:** pasting into a password field no longer shows the pasted text in
  the clear. The masked field forwarded the terminal's bracketed paste straight
  to its inner input, which rendered the cleartext (and, worse, staged nothing
  because the masked mirror was never updated). Paste is now masked exactly like
  typed input — bullets on screen, the real value mirrored for staging — and
  control characters (a trailing newline, tabs) are stripped.
- The Set-password dialog now **verifies that the two fields match** before
  accepting OK. Previously OK always closed the dialog, silently staging nothing
  when New and Confirm differed (or were empty); it now refuses to close and
  shows "The two passwords do not match." / "Enter a password." until they agree.
- Fixed a crash (`removal index … should be < len …`) when editing a password
  field whose masked mirror had desynced (triggered by the paste bug above); the
  backspace path is now bounds-safe as a belt-and-braces guard.
- Read-only multi-value fields edited via the modal picker (`objectClass`,
  membership, choice, password, …) now **scroll line-by-line** when their value
  block is taller than the form's viewport, instead of jumping straight to the
  next field and leaving the block's lower lines unreachable below the frame.

## 1.3.0 - 2026-07-23

### New

- **Concurrent-edit protection (optimistic concurrency).** When two people edit the
  same entry, eDAPtor no longer lets the second save silently overwrite the first.
  A save now asserts the version the entry had when you opened it; if it changed
  underneath you, eDAPtor re-reads the entry and either **rebases silently** (when
  the other change touched different attributes than yours) or, when your edits
  overlap theirs, opens an **"Entry changed"** dialog offering *Reload* (discard your
  edits and re-read), *Overwrite* (force your version), or *Cancel* (keep editing).
  Against a server that does not advertise the assertion control, a one-time notice
  warns that concurrent edits may be lost.

- Newly created entries now appear in the entry list immediately (and are
  selected) instead of only after a restart; renamed entries move rather than
  leaving a stale row behind.
- The entry list's incremental find is answered by the server (one-level search
  under the selected container), so entries created by other clients are found
  without a restart. Capped at 500 matches with a status-line notice.
- The `lookup` field's candidate list re-queries the server as you type instead
  of filtering a one-shot, capped load — candidates past the first 100 are now
  reachable.
- New **Alt+R** (File → Reload) re-runs the directory scan, keeping the selected
  container and entry; the open edit form is left untouched. A reload that fails
  now raises an error dialog instead of passing for a successful one.
- **Status messages are now actually shown.** The status line has a footer that
  reports what just happened — "Saved.", the reload's entry count, a failed
  search, a truncated find, and the one-time notice when the server does not
  support concurrent-edit protection. These messages existed before but were
  never rendered anywhere. A message is cleared as soon as you move on
  (switching container, opening another entry, searching, or editing a field),
  so it never hides the per-field key hints.
- Renaming a **container** now re-runs the scan, so its contents follow it under
  the new name instead of disappearing from the tree until a restart.
- Editing an attribute used in a tree or list label now refreshes that label in
  place, and the cached reverse-label lookups are dropped after every write
  (they previously kept showing values eDAPtor itself had changed).
- The entry list and tree no longer move the form on their own. Rebuilding a
  list (after a create, rename, reload or find) restores the highlight by DN
  instead of by row number, so it can no longer land on the wrong entry.
- Typing a find query no longer interrupts you with the "unsaved changes"
  prompt: the list narrows and highlights, but a form with unsaved edits stays
  put until you navigate deliberately.
- When the entry you are editing is deleted by someone else, edaptor now says
  so instead of silently moving you elsewhere — and if you have unsaved edits it
  asks whether to keep them, discard them, or re-create the entry.
- Selecting a container now opens its first entry in the form pane instead of
  only highlighting it — the entry pane no longer sits empty until you arrow onto
  a row. (A container's first entry is likewise shown at startup.) An
  edit-in-progress is never disturbed: the form only follows when nothing unsaved
  is open.
### Changed

### Fixed

- **Pasting into a form field now works.** A terminal paste (middle-click,
  Shift-Ctrl-V, or an X primary-selection paste) into a single-line field used to
  do nothing; it now inserts at the cursor. (Fixed upstream in tvision-rs 0.13.1,
  which edaptor now requires.)
- **Form no longer scrambles or re-orders after a save.** Saving an entry used to
  re-render the form with field labels and values misaligned and drop the profile
  `show` ordering (the form only realigned when you navigated to another entry and
  back). The re-read after a save now keeps the entry's field order, and the form
  pane realigns its cells whenever the field order changes.

## 1.2.1 - 2026-07-17

### Changed

- **New-entry create form takes focus.** Creating an entry (Alt-N) now moves the
  keyboard focus straight to the entry editor (the right-hand form pane), so you
  can start filling in fields immediately without Tabbing over from the tree/list.
### Fixed

- **`{auto:sambaSID}` now resolves the Samba domain on its own.** A profile that
  uses `sambaSID = "{auto:sambaSID}"` in `[profile.defaults]` without also
  declaring a `sambaSID` *widget* previously left the field empty, because the
  Samba domain SID was only ever discovered when a widget was present. The computed
  default now triggers the same domain discovery (auto-detected from a
  `sambaDomain` entry, or the static `[samba] domain_sid` fallback), so it fills as
  documented.

## 1.2.0 - 2026-07-17

### New

- **Computed `{auto:sambaSID}` default.** A profile default can now auto-populate
  `sambaSID` on create — `sambaSID = "{auto:sambaSID}"` in `[profile.defaults]`
  fills it from the sibling `uidNumber` (and the Samba domain) once the number is
  allocated, the same way `{next:…}` autonumbers fill. The field stays editable and
  keeps its manual Enter-to-generate action. See
  [Configuration → Defaults](https://oposs.github.io/edaptor/configuration/defaults.html).
### Changed

### Fixed

- **Derived password fields show an affordance instead of looking empty.** The
  Samba hashes maintained from the password (`sambaNTPassword`, `sambaPwdLastSet`)
  are now read-only and display *⟨updated automatically when you set the
  password⟩* while empty, instead of appearing as blank editable fields. They are
  written on save when you set the password and become visible once the entry is
  re-read.

- **Live-templated defaults now fill multi-valued targets.** A create-mode
  autofill such as `cn = "{givenName} {sn}"` now works when the target attribute is
  multi-valued (e.g. `cn`, `sn`), not only single-valued ones (`displayName`).
  Multi-valued fields render as an inline list editor; the autofill wrote only the
  underlying model, so the list cell stayed empty and the value was immediately
  read back as blank — the field looked like it never filled.

- **Set-password dialog rebuilt on real, focusable fields.** The New and Confirm
  fields are now proper focusable inputs with a visible caret and native Tab
  movement between them; typed characters show as bullets (`••••`) with no phantom
  "everything selected" block. Previously the fields were read-only display cells
  driven by an invisible active-field flag, so Tab looked dead and every keystroke
  rendered the bullets as a fully-selected block.

- **Create/edit form now honours the profile's `show` order.** The field order in
  the create and edit forms follows the profile's `show` list (the listed
  attributes lead, in order, right after `objectClass`), instead of being
  alphabetical. Previously `show` only reordered the browse view; the form was
  always alphabetical, so reordering `show` had no effect on it.

## 1.1.0 - 2026-07-16

### New

- **Companion entries on create.** A profile can declare `[profile.companion]` (e.g. a
  `posixGroup` mirroring a POSIX user); creating through the profile creates both
  entries — atomically via LDAP transactions (RFC 5805) when the server supports them,
  otherwise companion-first with the primary aborted on failure. The create confirmation
  previews both entries. See
  [Configuration → Companion Entries](https://oposs.github.io/edaptor/configuration/companion.html).

- **Live autofill for templated defaults (create mode).** A `[profile.defaults]`
  template such as `cn = "{givenName} {sn}"` now fills *and keeps updating* the
  target as you type its sources when creating an entry, until you edit the target
  yourself (clear it to re-arm). Literals and autonumbers are unchanged; editing
  existing entries is unaffected. See
  [Configuration → Defaults](https://oposs.github.io/edaptor/configuration/defaults.html).

- **`edaptor tui-create [<profile>] [--container <DN>]`.** Launch straight into a
  profile's create form. With no `<profile>` a chooser is shown first; `--container`
  defaults to the profile's `search_base`. An unknown profile name errors before the
  TUI starts.
### Changed

- **Creating above a profile's home OU now asks where to put the object.** Pressing
  New while standing above a profile's `search_base` prompts "Create where?" —
  the current branch or the profile's home OU — instead of silently composing the
  entry at the current (wrong) location.

### Fixed

- **PgUp/PgDn now page the entry form.** The scrollable form pane moves focus by a
  full viewport on Page keys (previously only arrow-by-arrow scrolling worked); the
  tree and leaf list panes already paged.

## 1.0.0 - 2026-07-08

### New

- **New `lookup` widget kind.** A scalar attribute (e.g. `gidNumber`) is shown in
  the form as `<value> (<name>)` and edited via an editable-combobox popup. Typing
  in the input drives the candidate list's incremental search (it narrows in place
  to matching rows); navigating the list (↑/↓ or Enter) copies the highlighted row
  back into the input, which enables **OK**. You can also just type a number freely.
  See [Widgets → The lookup kind](https://oposs.github.io/edaptor/configuration/widgets.html#the-lookup-kind).

- **Dynamic footer hints:** the bottom status line now shows context-sensitive
  keyboard hints that update as focus moves between fields. Each field kind
  displays its own hint (e.g. `↑↓ move · Enter next field` for text fields,
  reorder instructions for ordered list handles). No configuration required.

- **Inline multi-value editing:** free-text and ordered multi-value fields
  (e.g. `mail`, `olcAccess`) are now edited **in place** in the entry form — no
  modal dialog. Type directly into the bulleted list; **Enter** adds a value,
  **Ctrl+J** adds a wrapped continuation line (portable across terminals, unlike
  Ctrl+Enter which most terminals cannot distinguish from Enter),
  **Backspace/Delete** remove characters and empty items, **Home/End** and
  **←/→** move within an item, and **↑/↓** move between rows and cross to the
  neighbouring field at the top/bottom edge. Ordered fields additionally support
  **Ctrl+↑/↓** reorder and a `≡` handle (reachable with **←** at the start of any
  item). The field's block grows and shrinks
  live as values are added or removed. Built on the new `ListValueView` (a tvision
  `View` wrapping `ListModel`).

- Picker dialogs (object classes, membership, multi-select pickers) now use the
  conventional transfer layout — **Available on the left, the selected set on the
  right** — with wide **Add** and **Remove** buttons under their respective
  columns. The button under the currently-focused list is **highlighted** as the
  dialog's default action; both stay usable at all times (click, Alt-A/Alt-R, or
  Insert/Delete/Enter) and Tab skips them. The dialogs are **resizable** — drag
  the lower-right corner and the columns, buttons, and OK/Cancel reflow — down to
  a minimum size that keeps the two columns usable.

- tvision UI: clicking a form **label** now focuses the corresponding input field
  directly, without needing to navigate to it with the arrow keys.

- **Readable attribute labels:** the entry form now appends a short, human-readable
  hint next to cryptic attribute names — e.g. `sn (surname)`, `l (location)`,
  `ou (org. unit)` — so their meaning is obvious at a glance. Hints come from a small
  curated table of common LDAP abbreviations; descriptive or unlisted attributes
  (`givenName`, `uidNumber`, …) show their bare name.

- tvision UI: the entry list now shows a **`Filter:`** label to the left of the
  incremental-search box, making the filter prompt immediately recognisable.

- The samba domain SID is now discovered live from a `sambaDomain` directory
  entry at startup (when a `sambaSID` widget is configured), falling back to the
  configured `[samba] domain_sid`. When discovery succeeds, the algorithmic RID
  base is also taken from the directory (`sambaAlgorithmicRidBase`, default 1000),
  overriding any `[samba] algorithmic_rid_base` in config.

- **The TUI is now Turbo-Vision–based.** The user interface was migrated from
  ratatui to [tvision-rs](https://github.com/oetiker/tvision-rs): a frameless
  full-screen three-pane browser/editor with modal rich-field editors. The old
  ratatui implementation and the transitional `edaptor-tv` dev binary were
  removed, along with the `ratatui` / `tui-tree-widget` / `tui-prompts` /
  `crossterm` dependencies.

- **tvision UI: config picker at startup.** When more than one config is
  discovered in `~/.config/edaptor/` or `/etc/edaptor/`, a Turbo-Vision
  "Select configuration" dialog now lists them (name + description + path) so
  you can choose one; a single discovered config or an explicit `--config`
  skips the picker. (Startup-flow groundwork for the M5 cutover.)

- **tvision UI:** Save now performs the combined membership write end-to-end. When
  a form's membership (fan-out) field has staged changes, Save plans a combined
  save — the user's own MODIFY plus one MODIFY per touched group — previews the
  full multi-stanza LDIF in the confirm dialog, and on OK submits the multi-entry
  fan-out batch. The user's own `memberOf` is never written directly (it is
  overlay-maintained); only each group's `member` is modified. Forms without a
  membership change keep the existing single-entry Save path. A rename combined
  with a membership change is refused with a clear message (do them as separate
  saves).

- Removing the last member of a required-membership group (`groupOfNames` /
  `groupOfUniqueNames`) is now blocked client-side before saving, with a clear
  message; emptying a `posixGroup` (`memberUid` is optional) is still allowed.

- **tvision UI:** membership editor — a two-column "mover" dialog for fan-out
  `picker` fields (a `picker` with a `fanout` attribute, e.g. a user's group
  memberships). The left **Available** column is a search box over live LDAP
  candidates (groups) that refreshes as you type; the right **Members** column is
  the staged set, seeded from the field's current values. Insert / → moves the
  highlighted Available row into Members (de-duplicated by DN, case-insensitive);
  Delete / ← removes the highlighted Members row; Tab flips which column Up/Down
  navigate; Space types into the search box; Enter confirms the dialog. OK stages
  the chosen member set (the per-group fan-out write is produced by the
  combined-save path); Cancel discards it. The underlying write flow correlates
  the user's own MODIFY plus one MODIFY per touched group as a single batch that
  reports success only once every leg has landed.

- **tvision UI:** picker widget with live LDAP search. A `picker`-bound field
  (e.g. `gidNumber`, `member`, `memberUid`) opens a modal with a search box over
  a candidate list that refreshes as you type (server-side capped at 100).
  Single-select uses radio markers (a pick replaces); multi-select uses
  checkboxes (Insert toggles), with the current selection shown selected-first.
  Space types into the search box (so multi-word substring searches work); Enter
  confirms the dialog. A pick stores the candidate DN (`store = "dn"`) or a chosen
  scalar attribute (e.g. the group's `gidNumber`).

- **tvision UI:** activating a `sambaSID` field auto-generates the SID
  immediately (no popup) from the entry's `uidNumber` and the configured Samba
  domain. A missing `uidNumber` or unconfigured domain SID shows an error dialog
  and leaves the field manually editable.

- **tvision UI:** `choice` widgets (`loginShell`, `sambaAcctFlags`, …) are now
  editable via a modal radio / checkbox list. Single-select (Plain format)
  replaces the selection; multi-select (Bracketed format) toggles tokens while
  preserving any unmanaged letters (lossless merge). The dialog seeds the
  pre-checked state from the field's current value and stages the result live.

- Passwords can be set via a masked New/Confirm editor (create and edit),
  writing the configured attribute (plus the Samba NT hash when enabled); the
  editor refuses on an unencrypted connection.
- Create-form numeric fields with a `{next:MIN-MAX}` default auto-allocate the
  next free value via a background directory scan.
- New entries can be created from a profile in the tvision UI (Alt+N): a profile
  chooser (or single-profile fast path), a create-mode form with
  auto-injected/editable objectClass and live DN, validated and submitted as an
  LDAP ADD.
- **tvision UI:** the `objectClass` field is now editable via a schema-seeded
  multi-select picker (search + tick). Changing the set regenerates the form's
  fields live — newly-allowed attributes appear, now-disallowed ones are marked
  orphaned (dropped on save) — driven by a typed resync outcome.
- tvision UI (preview, `edaptor-tv`): the entry form is now editable for plain
  single-value attributes, with an LDIF-preview save confirmation, async writes
  (MODIFY + rename/MODRDN), and dirty-change guards on navigation and quit.
- tvision UI (preview): keyboard navigation — Tab/Shift-Tab switch panes;
  within a pane the arrow keys navigate (tree branches, leaf list while the
  search box keeps focus, and form fields). `edaptor-tv` also accepts
  `--config <path>` (matching the main binary).
- tvision UI (preview): the main window now runs frameless full-screen — the
  three panes fill the terminal edge-to-edge (no window border or title bar),
  while the menu bar and status line are kept.
- tvision UI (preview): the three panes now fill their area and the entry form
  scrolls — a vertical scrollbar appears when an entry has more attributes than
  fit, and every attribute is reachable (the former 32-row display cap is gone).
### Changed

- **Membership editor reads people as `cn (uid)`.** Both the *Available* and
  *Members* columns of the member editor now label people as `cn (uid)` (matching
  the entry list), instead of a bare common name. Entries without a `uid` (e.g.
  nested groups) keep their common name.

- **Existing members resolve on open.** When the membership editor opens, a
  group's current members are resolved to their friendly `cn (uid)` labels right
  away — previously a pre-existing member only got a readable label if it happened
  to appear in the (capped) candidate search, so members past the first 100 stayed
  shown as raw DNs.

- **Navigating the tree resets the entries search.** Moving the highlight in the
  branch tree (pane 1) now clears any active incremental search string in the
  entries list (pane 2), so the newly selected branch is always listed unfiltered
  instead of staying narrowed by the previous branch's find query.

- **Fresh light colour scheme.** The Solarized Light palette is replaced by a
  cleaner white-and-yellow theme: panes are white, separated only by the splitter's
  divider lines, and the **focused pane is tinted a soft post-it yellow** so "you
  are here" reads at a glance. The current row / default button use a fresh blue
  accent, editable fields render as white wells (the focused one tinted faintly
  blue), shortcut letters stay red, and the menu bar / status line sit on a light
  grey chrome. Colours remain centralised in `src/ui/theme.rs`.

- **Entry-form layout polish.** Every value cell now starts at the value column
  with a one-column pad of field background before its content, so editable inputs,
  inline lists and read-only values all line up in a single column (the editable
  input's well no longer juts a column to the left). The non-scrolling `dn` header
  is now rendered as a **title rule** — a double horizontal line with the DN punched
  through it — with a blank breathing line beneath it before the fields start, so it
  reads clearly as the panel's title.

- The example configs now list `userPassword` in the user profile's `show`
  order, so the password field surfaces near the top of the form (right after
  `mail`) instead of falling to the bottom with the remaining optional
  attributes.

- The entry form now lays out each attribute as **one variable-height block**
  instead of a single fixed row. Single-value text fields keep their inline
  editor. Free-text and ordered multi-value fields are edited **in place** as a
  bulleted list (no modal). Object-class, membership, picker, choice, and
  password fields render as a **read-only block** — a bulleted list, `<not set>`
  when empty, or `*****` for secrets — that highlights as a whole when focused;
  pressing any action key on such a block opens its existing modal editor.

- The main browser now splits its width **one-third / two-thirds**: the left
  column (branch tree + members list) takes a third and the entry form fills the
  remaining two-thirds, giving the editor more room.

- Upgraded **tvision-rs 0.10 → 0.11**, which adds a public `InputLine` caret API
  (`home`/`end`/`set_cursor_pos`) and derives the screen cursor from the caret
  offset on every frame. The form's caret-homing (see below) now calls `home()`
  instead of reaching into the field's internals.

- Multi-select `picker` fields (`memberUid`, `member`) now use the two-column
  Shuttle editor (Available | Members) with type-to-find, matching the
  objectClass and membership editors. The single-list checkbox picker is now
  single-select only. Fixed-vocabulary `choice` fields are unchanged. The form-pane summary for these fields now shows a member count (e.g. "‹3 members›") instead of the comma-joined values.

- Upgraded **tvision-rs 0.4 → 0.9** and moved all focus-driven highlighting onto
  the framework. The three browser panes now recede as a unit when unfocused via
  `Group::set_surface` (the pane background) and `ctx.owner_active()` (the list,
  outline, input and label content), and the entry form keeps its single-well
  look via the framework's default three-surface model (0.9): only the focused
  field is the bright well, others sit on the pane surface, an inactive pane
  recedes. The two-column shuttle now shows its **active/passive columns** for
  free — the focused list is bright, its sibling receded (`ListSurface`) — because
  each list's surface keys on its own focus, not the whole group's. This deletes
  edaptor's manual focus code: the leaf pane's list-`active` mirror, the form's
  per-draw label focus push, its `ScrollGroup` focus mirror, and its hand-rolled
  value-cell dimming and pane-background fills. No visual change to the panes; the
  internal focus-aware theme roles use the current names (`ListNormal`/`ListSurface`/
  `ListInactive`, `Outline*`, `Input*`).

- tvision UI: the **entry form pane** now matches the tree and entry panes
  visually. The header reads as a **title** (`dn` label + the DN value in bold);
  field **labels are right-aligned** — a shade lighter than the values — in a
  column sized to the longest label, so short and long names line up against their
  values; the **selected field's label gets the blue current-row highlight** (like
  the tree/leaf panes) while its value is the one bright "type here" well;
  non-selected fields carry **no special background** (plain text on the pane), and
  the whole pane **recedes to the deselected tone when it loses focus** (like the
  tree/leaf panes); the value editors **stretch to fill** the remaining width
  (reflowing when the splitter is dragged); and **`objectClass` is pinned to the
  top** of the form. Entering a field now places the caret at the **start** instead
  of selecting the whole value (which the first keystroke would have wiped).

- tvision UI: incremental search is now the list's **own built-in find** (from
  tvision-rs 0.4) instead of a separate search box. In the **Entries** pane and
  the `objectClass` editor, just type while the list is focused to filter it in
  place and highlight the match (Backspace widens, Esc clears) — the standalone
  `Filter:` box and the Shuttle's search box are gone. A query that matches
  nothing shows a **`No match: <query>`** placeholder (in the Entries pane the
  `‹self›` container row is filtered by the query too, so a non-matching search
  really does empty the list). The membership editor's candidate search still
  queries the directory (so it is not limited to an already-loaded page); typing
  there highlights matches and re-runs the LDAP search. Built on **tvision-rs
  0.4.0** (upgraded from 0.3).

- tvision UI: the main view was **re-laid out** — the directory tree (top-left)
  and the selected branch's entries (bottom-left) now share the left column, with
  the detail/edit form filling the full-height right column. Previously the three
  panes sat side by side. Tab order is unchanged (tree → entries → form).

- tvision UI: the interface now uses a **light Solarized-Light colour scheme** —
  cream/tan panels, dark slate text, blue accent — replacing the previous
  dark classic-blue palette. The theme is applied uniformly and is not
  user-configurable.

- tvision UI: all three panes share a uniform background; the focused pane is
  rendered in a brighter cream tone, unfocused panes are slightly greyed. Within
  the entry form, editable fields have a visibly brighter background than
  read-only labels, making edit affordances immediately apparent. The
  active/inactive contrast was **strengthened**: inactive panes now recede to the
  desktop tone (the previous one-step Solarized difference was imperceptible on
  most terminals).

- tvision UI: the **splitter dividers** between the three panes are now part of the
  light theme (a slate line on the desktop tone; blue while being dragged). They
  previously rendered with the old dark classic-blue defaults.

- tvision UI: the shared two-column editors (`objectClass` and group membership)
  are now a self-contained **Shuttle** view (an embedded `tvision-rs` widget,
  replacing the old `DualList` controller). Each column has **scroll bars** (shown
  while active) and the dialog carries visible **[Add]** / **[Remove]** buttons
  (Alt-A / Alt-R). To move a row: **Insert** (toward Selected) / **Delete** (away),
  the buttons, or **Enter while a list holds focus** (Enter elsewhere — e.g. the
  search box — still triggers the dialog's default **OK**). The previous **→/←
  move keys were removed** — those arrows now do normal focus traversal.

- tvision UI: in the dual-list editors (`objectClass` / membership), **Tab /
  Shift-Tab now move focus between the screen elements** (search box, the two
  lists, the Add/Remove/OK/Cancel buttons) the standard way. Previously Tab was
  consumed to flip which column the arrow keys drove, so it appeared to do
  nothing and the buttons were unreachable by keyboard. The arrow keys now drive
  whichever list holds focus.

- tvision UI: the **mouse wheel** in the entry form now moves the focused field
  (scrolling the form to follow it), so wheel scrolling advances the cursor
  instead of sliding the content out from under a stationary cursor.

- tvision UI: **Tab / Shift-Tab now cycle the three panes only** — they no longer
  descend into a pane's internal fields. Use the arrow keys to move within a pane.

- tvision UI: the tree and entry-list panes, and the entry form, now show a
  vertical scrollbar **only while focused and when content overflows**; the
  scrollbar disappears when the pane loses focus.

- tvision UI: the `objectClass` editor is now a two-column "mover" (the shared
  Shuttle view): the active classes sit on the left, the remaining known classes
  on the right. Highlight a class and press **Insert** (or **Enter**, or **[Add]**)
  to add it, **Delete** (or **[Remove]**) to remove it; Tab moves focus between the
  search box, the two lists and the buttons; the search box filters the available
  column. STRUCTURAL classes that were already on the entry are shown but locked
  (non-removable); a structural class added this session stays removable. The
  committed class set and downstream schema resync are unchanged.

- tvision UI: the group **membership** editor (the Shuttle's Available column) now
  hides candidates that are already members — the staged set is no longer offered
  for re-adding (previously such rows showed with a `✓` marker).

- tvision UI (preview): now builds against the released `tvision-rs` 0.3.0; the
  temporary git-pin for `exec_view_focused` has been removed.

### Fixed

- tvision UI: in a lookup pop-up (e.g. **Select gidNumber**), the text input no
  longer turns yellow while the candidate list has focus. A non-focused editable
  field now renders as a plain white well everywhere, so it blends into the white
  dialog instead of lighting up the active-pane tint precisely when it is *not*
  the focused control.

- tvision UI: in an inline multi-value field, **Backspace** on a blank bullet left
  by **Enter** (cursor at its start, nothing typed) now removes it and reverts the
  field to `<not set>`. Previously the blank `-` was stuck until you typed a
  character and deleted it, because the unset-collapse only ran on the
  content-deleting path, never at the start-of-first-item boundary.

- tvision UI: in an ordered (X-ORDERED) inline list, the `≡` reorder handle is now
  reachable from **every** item, not just the first. Pressing **←** at the start of
  a bullet steps onto that item's handle first; a further **←** then moves to the
  previous line. Previously **←** at the start of any line but the first jumped
  straight to the previous item, so those items' handles could never be reached.

- tvision UI: navigating between entries that have an **X-ORDERED** field (e.g. a
  group's `description` configured as `x_ordered`) no longer pops the spurious
  "unsaved changes" guard when nothing was edited. The inline editor canonicalises
  the `{n}` ordering prefixes on load, so a value stored without them (or with
  non-canonical ones) looked changed the instant the form synced. The dirty check
  now compares the ordered sequence with the `{n}` prefixes stripped — a genuine
  reorder or content edit is still detected, but pure re-serialization is not.

- tvision UI: editing a multi-value field whose inline list is **taller than the
  form pane** (e.g. the `memberUid` of a large group) no longer makes the view
  "ping-pong" — flipping between the list's top and bottom edge on every frame so
  the caret could never be seen. The form now scrolls to keep the **caret row**
  visible while editing an oversized list block, instead of trying to fit the
  whole block (which is impossible) and oscillating.

- tvision UI: the entry form's value editors now line up flush with the read-only
  value blocks (DN, lists, launch fields). Editable text fields render as an
  `InputLine`, which insets its content one column; that column is now reclaimed so
  values like `homeDirectory` / `uidNumber` no longer sit one character to the
  right of everything else.

- tvision UI: the **Discard** button in the unsaved-changes guard dialog is no
  longer cramped. The standard 10-column button was too narrow for its label, so
  the text ran into the drop shadow; the guard's buttons now use a wider face that
  keeps a padding column after every label.

- tvision UI: the object-class and membership picker dialogs can now be closed
  with the frame's **close icon** (top-left `[■]`) again. The embedded transfer
  widget was sized to the full dialog rect, so it sat on top of the frame border
  and swallowed the close/move/resize hot-zones (Esc and the Cancel button were
  unaffected). The widget is now a tight, self-contained control — no built-in
  outer padding, laid out edge-to-edge — that the dialog places in its interior
  (a 1-cell breathing gap inside the frame, above the OK/Cancel row), so the frame
  controls stay hittable.

- tvision UI: moving through the entry form now places the text caret at the
  **beginning** of each field instead of the end. Turbo Vision select-alls a field
  on focus (caret at the end); the form clears that selection and homes the caret,
  and a background repaint (e.g. an autonumber result arriving) no longer bumps the
  focused field's caret to the end.

- tvision UI: the **focused pane is now clearly indicated** in the three-pane
  browser. The pane with keyboard focus shows the bright (base3) surface with a
  blue current-row highlight, while the two unfocused panes recede to the darker
  desktop tone and show their current row in a faded blue. Previously the
  entry-list pane never dimmed and always drew the bright blue cursor (its list
  stayed "active" because the `selected` state does not fan out of the owning
  group), and the tree/form pane backgrounds keyed off `active` — true for every
  pane in the window — so neither dimmed. The list pane now syncs its `active`
  flag to the pane's real focus, and the **tree pane brightens/dims with focus**
  via tvision-rs 0.5's new focus-aware outline surface
  (`OutlineNormal`/`OutlineNormalInactive`).

- tvision UI: the **mouse wheel now scrolls the pane under the pointer** in the
  three-pane main view. Previously the wheel always scrolled one pane (the form)
  regardless of where the cursor was, because tvision delivers wheel events
  non-positionally; each pane now ignores a wheel whose cursor is over a sibling
  so it reaches the pane actually under the pointer.

- tvision UI: the entry form pane's **scroll bar now tracks the cursor (the
  focused field) like the list panes**, instead of the raw scroll offset. The
  thumb follows the highlight as you move through fields, the bar shows a thumb
  the moment the form opens (previously it had none until the first scroll), and
  dragging the thumb now moves the focused field.

- tvision UI: in the entry form pane, **arrow-down on the last field (and the
  mouse wheel at the bottom) no longer wraps focus back to the top** — focus now
  clamps at the first and last field, matching the list panes. Previously moving
  past either end jumped to the opposite end.

- tvision UI: in the two-column editors (`objectClass` / membership), the **mouse
  wheel now scrolls the column under the pointer** instead of always scrolling one
  fixed column. The scroll bar consumed the wheel non-positionally, so whichever
  column's bar the widget offered first ate every wheel event regardless of where
  the cursor was; the Shuttle now routes the wheel to the hovered column's list.

- tvision UI: in the `objectClass` editor, **a structural class added during the
  edit could not be removed again** — every STRUCTURAL class was locked, including
  ones just added. Now only the structural classes that were already on the entry
  at open are locked (marked `*`); a structural class you add this session stays
  removable, so an add can be undone.

- tvision UI: in the dual-list editors (`objectClass` / membership), **Remove (and
  the Delete key / [Remove] button) could silently do nothing**. The list widget
  re-sorts its rows internally (and the lock marker shifts locked rows to the
  end), so the highlighted *display* row no longer lined up with the underlying
  row index — Remove often targeted a locked structural class and was rejected.
  The highlight is now resolved by matching the displayed row, so Remove always
  acts on the class you selected.

- tvision UI: **adding or removing an objectClass crashed the application**
  (`index out of bounds` in the form pane). The form only rebuilt its cells when
  the entry's DN changed, but an objectClass change regenerates the MUST/MAY
  fields on the *same* entry — so the field list grew while the cell vector went
  stale. The form now rebuilds its cells whenever the field set changes size.

- tvision UI: the entry form could **freeze the application** when the focused
  field was scrolled outside the visible area (e.g. via mouse-wheel scrolling) —
  the hardware cursor was driven off the pane. The form now suppresses the cursor
  while the focused field is off-screen, and wheel scrolling keeps the focused
  field (and cursor) on screen, so the freeze can no longer occur.

- tvision UI: the entry form's scrollbar showed whenever the form overflowed, even
  when the form pane was **not** focused — inconsistent with the tree/list panes.
  It now follows the same rule: visible only while the form pane is focused and
  overflowing.

- tvision UI: the unsaved-changes guard dialog (Save / Discard / Stay) was too
  narrow — buttons touched the dialog edge. It is now wider so all three buttons
  have adequate spacing.

- tvision UI (preview): the Save-confirm and unsaved-changes guard dialogs opened
  with the wrong button focused (Cancel / Stay), so pressing Enter cancelled the
  save instead of confirming it — a save could not be completed by keyboard. The
  dialogs now open with the primary action (Save) focused. (Uses tvision-rs's
  `exec_view_focused`, released in 0.3.0.)
- tvision UI (preview): switching to another entry while a form had unsaved
  changes did nothing when driven by the **mouse** — no save prompt, and the form
  got stuck. The unsaved-changes guard now fires consistently for keyboard *and*
  mouse: a dirty form is **pinned** (no other entry is shown) until you choose
  Save / Discard / Stay, and **Stay** snaps the list highlight back to the form on
  screen. When the form is clean it still follows the highlight as you browse.
- tvision UI (preview): cancelling the save-confirm raised by an unsaved-changes
  guard now snaps the list highlight back to the form being edited; and changing
  branch in the tree while the form is dirty now raises the same guard (Stay
  reverts the tree, Discard/Save behave as on a leaf change).

## 0.4.0 - 2026-06-12

### New

- **Space toggles/selects in choice widgets.** In a fixed checkbox/radio list
  (e.g. `loginShell`, `sambaAcctFlags`), pressing Space now toggles a multi-select
  option or radio-selects a single-select option — the same as Enter. Search
  pickers are unchanged: Space there is still a literal search character.
- **`edaptor passwd` accepts a bare username**, not just a full DN. A username
  (any argument without an `=`) is resolved to a DN by searching every configured
  profile's `search_base` for `(<rdn_attr>=<username>)`. The lookup runs **before**
  the password prompt, so an unknown or ambiguous username fails immediately
  (with the matching DNs listed on ambiguity) instead of after typing the
  password twice. The resolved DN is printed before the prompt for confirmation.
- `examples/oposs-openldap.toml` — ready-to-use config template for directories
  managed by the [oposs.openldap](https://github.com/oposs/oposs.openldap)
  Ansible role (POSIX users, groupOfNames + posixGroup, Samba and mailAccount
  optional blocks).
- **`auth.method = "external"`** — SASL EXTERNAL bind over a Unix domain socket
  (`ldapi:///`). Allows password-free root access when running on the slapd
  host; no TLS required. `ldapi://` connections are also treated as secure for
  password-change operations.
- **Config auto-discovery** — edaptor now searches `~/.config/edaptor/*.toml`
  and `/etc/edaptor/*.toml` at startup. A single config is used silently;
  multiple configs trigger a ratatui picker. The `--config` flag bypasses
  discovery as before.
- **`[meta]` table** in config files — optional `name` and `description` fields
  displayed in the startup picker.
- **ObjectClass-driven attributes**: When the `objectClass` field is edited via
  the new schema-seeded picker, the edit form immediately injects fields for all
  MUST and MAY attributes introduced by the new class, and marks attributes no
  longer permitted by any remaining class as _orphaned_ (shown crossed out). All
  changes — objectClass modification, new attribute values, and attribute deletions
  — are sent as a single atomic LDAP `ModifyRequest`.
- **`sambaSID` auto-generate**: an empty `sambaSID` field shows
  `⟨Enter to auto-generate⟩`. Pressing Enter computes the SID from the entry's
  `uidNumber` and the domain context; missing prerequisites (no domain SID,
  empty/non-numeric `uidNumber`) surface a specific error. The field stays
  editable for manual override. The domain SID is discovered at startup from a
  live `sambaDomain` entry, falling back to `[samba].domain_sid` in the config.
- **Next-number allocation on demand**: in a create form, a field whose default
  is `{next:MIN-MAX}` (e.g. `uidNumber`, `gidNumber`) now shows
  `⟨Enter to allocate⟩`. Pressing Enter scans the directory and fills the next
  free number immediately, so dependent widgets (like `sambaSID` auto-generate)
  can use it before save. Skipping it still works — the value is allocated at
  save time as before. The field stays editable for manual override.
### Changed

- Widget configuration is now auto-applied for standard LDAP schemas
  (posixAccount, posixGroup, shadowAccount, sambaSamAccount, groupOfNames,
  groupOfUniqueNames, inetOrgPerson, OpenLDAP cn=config). A typical deployment
  no longer needs `[profile.widget]` entries for these well-known attributes.
- Attributes flagged `NO-USER-MODIFICATION` in the server's subschema are
  automatically rendered read-only, even without explicit widget config.
- `userPassword` is now automatically treated as a password field for entries
  with `person`, `inetOrgPerson`, or `posixAccount` objectClasses.
- New widget kind `readonly`: marks an attribute display-only (excluded from
  the changeset). Available in user config for custom schemas.
- New widget kind `x_ordered`: handles OpenLDAP X-ORDERED attributes
  (`{n}` prefix management). Available in user config for custom schemas.
- `memberOf`, `sambaNTPassword`, `sambaLMPassword` are now read-only by
  default via the built-in schema bundle (previously hardcoded).
- `j`/`k` accepted as aliases for ↓/↑ in the tree pane, profile-chooser overlay,
  and config-discovery picker.

### Fixed

- `auth.method = "external"` (SASL EXTERNAL / ldapi) no longer forces read-only
  mode. Only a `simple` bind with no `bind_dn` is treated as anonymous.

## 0.3.0 - 2026-06-09

### New

- **Configurable widget palette** via `[profile.widget.<attr>]` — bind an
  attribute to a richer editor than a plain text box:
  - `kind = "choice"` — pick from a fixed vocabulary and (de)serialize a single
    value. Shipped for `sambaAcctFlags` (multi-select account flags, losslessly
    preserving flags the UI does not surface) and `loginShell` (single-select
    from a configured shell list). Read-only fields show a human-readable summary;
    Enter opens a checklist/radio popup.
  - `kind = "password"` — turns the attribute into a masked **set-password
    field**. Enter on it (or on any derived Samba password attribute) opens a
    New+Confirm popup that updates `userPassword` and, when `samba = true`,
    `sambaNTPassword` + `sambaPwdLastSet` in one atomic change.
  - `kind = "picker"` — populate an attribute from a live candidate search and
    store the picked value(s) in this entry (value lookup like `gidNumber`, or a
    DN/scalar list like `member`/`memberUid`). `candidate` is a `[[profile]]`
    name or an inline `{ base, object_classes, … }` scope.
  - `kind = "membership"` — fan this entry's DN into a back-reference attribute
    (`via`) on each picked candidate (e.g. `memberOf` writes `member` on each
    chosen group).
### Changed

- **Pickers are now configured with `[profile.widget.<attr>] kind = "picker"` /
  `"membership"`** instead of `[profile.picker.<attr>]`, which has been removed.
- **Passwords are now configured with `[profile.widget.<attr>] kind = "password"`**
  instead of `[profile.password]`, which has been removed.
- **Password and hash attributes (`userPassword`, `sambaNTPassword`,
  `sambaLMPassword`) are read-only inline** and changed only through the
  set-password popup — preventing a typed cleartext password from being written
  verbatim into a hash attribute.
- **Password changes require an encrypted connection** (`ldaps://` or
  `start_tls = true`); the popup refuses to open on a plaintext connection.

### Fixed

- Password-profile entries no longer appear permanently "dirty" (which popped a
  spurious Save/Discard/Stay guard on every navigation between entries).
- Secret values (passwords, NT hashes) are no longer shown in clear in the change
  (LDIF) preview — they are masked as `********` regardless of how they enter the
  change.

## 0.2.0 - 2026-06-08

### New

- Configurable, presence-keyed, width-aware DIT tree labels via `[[tree.label]]`
  rules. The structural RDN is now always shown by default (e.g.
  `ou=people (People)`), and narrow panes degrade gracefully while keeping the RDN.
### Changed

- DIT tree branch labels now always include the RDN by default (previously a
  node with a `description` showed only the description).

### Fixed

## 0.1.0 - 2026-06-04

### New

- Schema-driven TUI for administering an OpenLDAP directory: browse, create,
  edit, rename, and delete users and groups with forms generated from live
  `objectClass` definitions (`cn=subschema`).
- TOML configuration with entry profiles, defaults (literal / template /
  `{next:MIN-MAX}` auto-number), inline passwords, the full Samba lifecycle, and
  unified `[profile.picker.<attr>]` candidate pickers.
- Three-pane ratatui interface with symmetric membership editing and on-demand
  LDIF preview of the exact change before it is applied.
- rustls TLS backend (custom CA, optional StartTLS, connect timeout).
- Provisioned podman test server (`scripts/test-ldap.sh`) and `edaptor passwd <dn>` CLI.
### Changed

### Fixed
