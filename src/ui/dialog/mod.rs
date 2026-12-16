//! Modal dialogs for the edit/write spine. Builders return `Box<dyn View>` run via
//! `Program::exec_view`; buttons use the modal-exit commands so `exec_view` returns
//! which was pressed. All `exec_view` calls live in `ui::app::dispatch`.

// Submodules declared here — implementations live in their own files.
// pub(crate) keeps them visible within the crate while avoiding dead_code
// warnings (each is referenced from the smoke tests below).
pub mod config_picker;
pub mod confirm;
pub mod conflict;
pub mod container_chooser;
pub mod delete;
pub mod error;
pub mod guard;
pub mod profile_chooser;
pub mod vanished;

use tvision_rs::Command;

/// The user's answer to the dirty guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardDecision {
    Save,
    Discard,
    Stay,
}

/// Map a guard dialog's returned command to a decision. `YES`=Save, `NO`=Discard,
/// anything else (incl. `CANCEL` / window close) = Stay (the safe default).
pub fn guard_decision(answer: Command) -> GuardDecision {
    if answer == Command::YES {
        GuardDecision::Save
    } else if answer == Command::NO {
        GuardDecision::Discard
    } else {
        GuardDecision::Stay
    }
}

/// The user's answer to the vanished-entry dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VanishedDecision {
    Recreate,
    Discard,
    KeepEditing,
}

/// Map a vanished dialog's returned command to a decision. `YES`=Re-create,
/// `NO`=Discard, anything else (incl. `CANCEL` / window close) = Keep editing
/// (the safe default).
pub fn vanished_decision(answer: Command) -> VanishedDecision {
    if answer == Command::YES {
        VanishedDecision::Recreate
    } else if answer == Command::NO {
        VanishedDecision::Discard
    } else {
        VanishedDecision::KeepEditing
    }
}

/// The user's answer to the concurrent-modification dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictDecision {
    Reload,
    Overwrite,
    KeepEditing,
}

/// Map a conflict dialog's returned command to a decision. `NO`=Reload,
/// `YES`=Overwrite, anything else (incl. `CANCEL` / Esc) = Keep editing.
pub fn conflict_decision(answer: Command) -> ConflictDecision {
    if answer == Command::NO {
        ConflictDecision::Reload
    } else if answer == Command::YES {
        ConflictDecision::Overwrite
    } else {
        ConflictDecision::KeepEditing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tvision_rs::Command;

    // --- conflict dialog ---

    /// Every button must end the modal loop: a tvision Dialog closes only on
    /// OK / CANCEL / YES / NO, so a custom command leaves the dialog open and
    /// the button does nothing (the old Overwrite and Cancel buttons).
    #[test]
    fn every_conflict_button_ends_the_dialog() {
        let closing = [Command::OK, Command::CANCEL, Command::YES, Command::NO];
        for (label, cmd) in conflict::BUTTONS {
            assert!(closing.contains(&cmd), "{label} must end the dialog");
        }
    }

    #[test]
    fn conflict_buttons_map_to_their_decisions() {
        let by_label = |l: &str| {
            conflict::BUTTONS
                .iter()
                .find(|(label, _)| label.contains(l))
                .map(|(_, c)| conflict_decision(*c))
        };
        assert_eq!(by_label("eload"), Some(ConflictDecision::Reload));
        assert_eq!(by_label("verwrite"), Some(ConflictDecision::Overwrite));
        assert_eq!(by_label("ancel"), Some(ConflictDecision::KeepEditing));
        // Esc posts CANCEL: it must keep the edits, never discard them.
        assert_eq!(
            conflict_decision(Command::CANCEL),
            ConflictDecision::KeepEditing
        );
    }

    // --- guard_decision unit tests ---

    #[test]
    fn yes_is_save_no_is_discard_else_stay() {
        assert_eq!(guard_decision(Command::YES), GuardDecision::Save);
        assert_eq!(guard_decision(Command::NO), GuardDecision::Discard);
        assert_eq!(guard_decision(Command::CANCEL), GuardDecision::Stay);
        assert_eq!(
            guard_decision(Command::custom("whatever")),
            GuardDecision::Stay
        );
    }

    // --- builder smoke tests (prevent dead_code under clippy -D warnings) ---

    #[test]
    fn confirm_builds_without_panic() {
        let _v = confirm::build("dn: cn=test,dc=example,dc=com\nchangeType: modify\n");
        // If Dialog + StaticText + button_row construction panics, this fails.
    }

    #[test]
    fn error_builds_without_panic() {
        let _v = error::build("LDAP error: insufficient access");
    }

    #[test]
    fn conflict_builds_without_panic() {
        let _v = conflict::build("Conflicting attribute(s): description.");
    }

    #[test]
    fn guard_builds_without_panic() {
        let _v = guard::build();
    }

    #[test]
    fn vanished_builds_without_panic() {
        let _v = vanished::build("cn=gone,ou=p,dc=x");
    }

    // --- vanished_decision unit tests ---

    #[test]
    fn vanished_decision_maps_the_three_commands() {
        assert_eq!(vanished_decision(Command::YES), VanishedDecision::Recreate);
        assert_eq!(vanished_decision(Command::NO), VanishedDecision::Discard);
        assert_eq!(
            vanished_decision(Command::CANCEL),
            VanishedDecision::KeepEditing
        );
    }

    #[test]
    fn config_picker_builds_without_panic() {
        use std::cell::RefCell;
        use std::path::PathBuf;
        use std::rc::Rc;
        let items = vec![config_picker::PickerItem {
            name: "a".into(),
            description: "desc".into(),
            path: PathBuf::from("/tmp/a.toml"),
        }];
        let (_v, _id) = config_picker::build(items, Rc::new(RefCell::new(None)));
    }

    #[test]
    fn profile_chooser_builds_without_panic() {
        use crate::ldap::worker::RawSubschema;
        use crate::workflows::structure::Structure;
        use std::cell::RefCell;
        use std::rc::Rc;
        let schema = crate::schema::SchemaModel::from_raw(&RawSubschema::default());
        let st = crate::ui::state::UiState::new_for_test(
            Structure::build("dc=example,dc=org", vec![]),
            schema,
            "dc=example,dc=org".into(),
            Vec::new(),
            Vec::new(),
        );
        let shared = Rc::new(RefCell::new(st));
        let _v = profile_chooser::build(vec!["People".into(), "Groups".into()], shared);
    }

    #[test]
    fn container_chooser_builds_without_panic() {
        use crate::ldap::worker::RawSubschema;
        use crate::workflows::structure::Structure;
        use std::cell::RefCell;
        use std::rc::Rc;
        let schema = crate::schema::SchemaModel::from_raw(&RawSubschema::default());
        let st = crate::ui::state::UiState::new_for_test(
            Structure::build("dc=example,dc=org", vec![]),
            schema,
            "dc=example,dc=org".into(),
            Vec::new(),
            Vec::new(),
        );
        let shared = Rc::new(RefCell::new(st));
        let _v = container_chooser::build(
            "dc=example,dc=org".into(),
            "ou=people,dc=example,dc=org".into(),
            shared,
        );
    }
}
