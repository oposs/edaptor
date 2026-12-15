//! The concurrent-modification dialog: shown when a save is refused because the
//! entry changed on the server since it was read (rc 122) and the change overlaps
//! the attributes we are writing. Offers Reload (discard our edit and re-read),
//! Overwrite (re-assert against the new version, keeping our values), or Cancel.
//!
//! A tvision `Dialog` ends its modal loop only on `OK` / `CANCEL` / `YES` /
//! `NO`: a button bound to a custom command would leave the dialog open. So the
//! three answers are mapped onto those commands; see [`super::conflict_decision`].

use tvision_rs::dialog::ButtonLayout;
use tvision_rs::{ButtonFlags, ButtonRowAlign, Command, Dialog, Rect, StaticText, View, ViewId};

/// The buttons, in display order, with the command each one ends the dialog
/// with. Reload is first and the default; Esc (`CANCEL`) keeps editing.
pub(crate) const BUTTONS: [(&str, Command); 3] = [
    ("~R~eload", Command::NO),
    ("~O~verwrite", Command::YES),
    ("~C~ancel", Command::CANCEL),
];

/// Build the conflict dialog. Returns the view and the button id to focus (Reload,
/// the safe default).
pub fn build(text: &str) -> (Box<dyn View>, ViewId) {
    let mut dlg = Dialog::new(Rect::new(0, 0, 64, 13), Some("Entry changed".to_string()));
    dlg.state_mut().options.center_x = true;
    dlg.state_mut().options.center_y = true;
    // "Overwrite" is wider than a classic 10-column button face; Uniform sizes
    // all three faces to fit the longest label.
    dlg.set_button_layout(ButtonLayout::Uniform);
    dlg.insert_child(Box::new(StaticText::new(
        Rect::new(2, 2, 62, 9),
        text.to_string(),
    )));
    let rows: Vec<(&str, Command, ButtonFlags)> = BUTTONS
        .iter()
        .enumerate()
        .map(|(i, (label, cmd))| {
            (
                *label,
                *cmd,
                ButtonFlags {
                    default: i == 0,
                    ..ButtonFlags::new()
                },
            )
        })
        .collect();
    let ids = dlg.button_row(&rows, ButtonRowAlign::Center);
    (Box::new(dlg), ids[0])
}
