//! Alt+D confirmation: the entry, the groups that lose it, and (when the
//! profile declares one) a checkbox for the companion entry. Cancel is the
//! default, so Enter or Esc on an unread dialog never deletes.

use tvision_rs::{
    ButtonFlags, ButtonRowAlign, CheckBoxes, Command, Dialog, FieldValue, Rect, StaticText, View,
    ViewId,
};

use crate::ui::dialog::error::wrap;

/// Returned by the Delete button. A dialog ends its modal loop only on
/// OK/Cancel/Yes/No, so Delete must be one of those rather than a custom command.
pub const DELETE: Command = Command::YES;

/// Dialog width; fits an 80-column terminal with its shadow.
const DLG_W: i32 = 76;
/// Text column inside the frame margins.
const TEXT_W: i32 = DLG_W - 4;
/// The companion DN is indented under the checkbox label.
const INDENT: i32 = 6;
/// Rows above the text (frame + blank) and below it (blank + buttons + frame).
const CHROME_TOP: i32 = 2;
const CHROME_BOTTOM: i32 = 4;
/// Most body rows shown, so the dialog stays on a 40-row screen.
const MAX_BODY_H: i32 = 24;

/// Build the dialog. `body` comes from `DeletePlan::dialog_text`;
/// `companion` is the text under the checkbox and its initial state.
/// Returns the view and the checkbox id, to read back with [`ticked`].
pub fn build(body: &str, companion: Option<(&str, bool)>) -> (Box<dyn View>, Option<ViewId>) {
    let body_lines: Vec<String> = wrap_indented(body, TEXT_W as usize)
        .into_iter()
        .take(MAX_BODY_H as usize)
        .collect();
    let body_h = body_lines.len() as i32;
    let comp_lines: Vec<String> = companion
        .map(|(text, _)| wrap_indented(text, (TEXT_W - INDENT) as usize))
        .unwrap_or_default();
    // blank row + checkbox row + the DN lines
    let comp_h = if companion.is_some() {
        2 + comp_lines.len() as i32
    } else {
        0
    };
    let h = CHROME_TOP + body_h + comp_h + CHROME_BOTTOM;
    let mut dlg = Dialog::new(Rect::new(0, 0, DLG_W, h), Some("Delete entry".to_string()));
    dlg.state_mut().options.center_x = true;
    dlg.state_mut().options.center_y = true;
    let mut y = CHROME_TOP;
    dlg.insert_child(Box::new(StaticText::new(
        Rect::new(2, y, 2 + TEXT_W, y + body_h),
        body_lines.join("\n"),
    )));
    y += body_h;
    let mut box_id = None;
    if let Some((_, on)) = companion {
        y += 1;
        let mut cb = CheckBoxes::new(
            Rect::new(2, y, 2 + TEXT_W, y + 1),
            vec!["~A~lso delete the companion group".into()],
        );
        cb.cluster.value = u32::from(on);
        box_id = Some(dlg.insert_child(Box::new(cb)));
        y += 1;
        dlg.insert_child(Box::new(StaticText::new(
            Rect::new(2 + INDENT, y, 2 + TEXT_W, y + comp_lines.len() as i32),
            comp_lines.join("\n"),
        )));
    }
    // Cancel is inserted last: a modal opens on its last selectable child, and
    // it is the default button, so Enter cancels too.
    dlg.button_row(
        &[
            ("~D~elete", DELETE, ButtonFlags::new()),
            (
                "~C~ancel",
                Command::CANCEL,
                ButtonFlags {
                    default: true,
                    ..ButtonFlags::new()
                },
            ),
        ],
        ButtonRowAlign::Right,
    );
    (Box::new(dlg), box_id)
}

/// [`wrap`] each line on its own, keeping its leading blanks (the group list
/// is indented under its heading; `wrap` alone drops them).
fn wrap_indented(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let body = line.trim_start_matches(' ');
        let indent = &line[..line.len() - body.len()];
        let w = width.saturating_sub(indent.len()).max(1);
        out.extend(wrap(body, w).into_iter().map(|l| format!("{indent}{l}")));
    }
    out
}

/// Whether the companion checkbox ended ticked (its value is a bit word).
pub fn ticked(value: Option<FieldValue>) -> bool {
    matches!(value, Some(FieldValue::Bits(b)) if b & 1 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_with_and_without_a_companion() {
        let (_v, id) = build("uid=a,dc=x\n\nThis cannot be undone.", None);
        assert!(id.is_none());
        let (_v, id) = build(
            "uid=a,dc=x",
            Some(("cn=a,dc=x\n(it has other members)", false)),
        );
        assert!(id.is_some());
    }

    #[test]
    fn wrapping_keeps_the_indent_of_listed_groups() {
        assert_eq!(
            wrap_indented("It is also removed from:\n  cn=g,dc=x", 40),
            vec!["It is also removed from:", "  cn=g,dc=x"]
        );
        assert_eq!(wrap_indented("  abcdef", 6), vec!["  abcd", "  ef"]);
    }

    #[test]
    fn the_delete_button_ends_the_modal() {
        // Dialog ends its modal loop only on these four commands.
        assert!([Command::OK, Command::CANCEL, Command::YES, Command::NO].contains(&DELETE));
    }

    #[test]
    fn the_checkbox_bit_reads_back_as_ticked() {
        assert!(ticked(Some(FieldValue::Bits(1))));
        assert!(!ticked(Some(FieldValue::Bits(0))));
        assert!(!ticked(None));
    }
}
