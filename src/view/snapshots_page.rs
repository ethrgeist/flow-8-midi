use crate::model::{flow8::{FLOW8Controller, SNAPSHOT_COUNT}, message::InterfaceMessage};
use iced::{
    widget::{button, column, container, row, text, text_input, Space},
    Center, Element, Fill,
};

const GRID_COLS: usize = 4;

const EMPTY_NUM_COLOR: iced::Color = iced::Color {
    r: 0.45,
    g: 0.45,
    b: 0.45,
    a: 1.0,
};

const AVAILABLE_NUM_COLOR: iced::Color = iced::Color {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 1.0,
};

const AVAILABLE_NAME_COLOR: iced::Color = iced::Color {
    r: 0.85,
    g: 0.85,
    b: 0.85,
    a: 1.0,
};

pub fn view_snapshots(controller: &FLOW8Controller) -> Element<'_, InterfaceMessage> {
    // Saving, renaming and deleting only work over Bluetooth.
    let manage = controller.snapshot_manage && controller.ble_live();
    let mut rows: Vec<Element<'_, InterfaceMessage>> = Vec::new();

    for chunk_start in (0..SNAPSHOT_COUNT).step_by(GRID_COLS) {
        let mut row_items: Vec<Element<'_, InterfaceMessage>> = Vec::new();
        for i in chunk_start..((chunk_start + GRID_COLS).min(SNAPSHOT_COUNT)) {
            let snapshot_num = i + 1;
            let name = controller
                .snapshot_names
                .get(i)
                .and_then(|n| n.as_ref());

            let has_name = name.is_some();

            let btn_content = match name {
                Some(n) => column![
                    text(format!("{:02}", snapshot_num))
                        .size(20)
                        .align_x(Center)
                        .color(AVAILABLE_NUM_COLOR),
                    text(n.as_str())
                        .size(15)
                        .align_x(Center)
                        .color(AVAILABLE_NAME_COLOR),
                ]
                .align_x(Center)
                .spacing(4),
                None => column![
                    text(format!("{:02}", snapshot_num))
                        .size(20)
                        .align_x(Center)
                        .color(EMPTY_NUM_COLOR),
                    text(" ").size(15),
                ]
                .align_x(Center)
                .spacing(4),
            };

            let selected = manage && controller.snapshot_selected == Some(i as u8);
            let btn = button(btn_content)
                .on_press(if manage {
                    InterfaceMessage::SnapshotSelect(i as u8)
                } else {
                    InterfaceMessage::LoadSnapshot(i as u8)
                })
                .padding([16, 16])
                .width(Fill)
                .style(if selected {
                    button::success
                } else if has_name {
                    button::primary
                } else {
                    button::secondary
                });

            row_items.push(btn.into());
        }

        let remaining = GRID_COLS - row_items.len();
        for _ in 0..remaining {
            row_items.push(Space::new().width(Fill).into());
        }

        rows.push(
            row(row_items)
                .spacing(8)
                .width(Fill)
                .into(),
        );
    }

    let grid = column(rows).spacing(8);

    let footer: Element<'_, InterfaceMessage> = if manage {
        manage_panel(controller)
    } else {
        button(text("Reset to Default").size(14).align_x(Center))
            .on_press(InterfaceMessage::ResetMixer)
            .padding([12, 24])
            .width(Fill)
            .style(button::danger)
            .into()
    };

    let mut header = row![text("Mixer Snapshots").size(18), Space::new().width(Fill)].align_y(Center);
    if controller.ble_live() {
        header = header.push(
            button(text(if manage { "Done" } else { "Manage" }).size(14))
                .on_press(InterfaceMessage::SnapshotManage(!manage))
                .padding([6, 16])
                .style(if manage { button::success } else { button::secondary }),
        );
    }

    let content = column![
        header,
        Space::new().height(12),
        grid,
        Space::new().height(16),
        footer,
    ]
    .align_x(Center)
    .spacing(4)
    .padding(20)
    .width(Fill);

    container(content)
        .width(Fill)
        .height(Fill)
        .align_x(Center)
        .into()
}

/// Save / rename / delete controls for the selected slot.
fn manage_panel(controller: &FLOW8Controller) -> Element<'_, InterfaceMessage> {
    let Some(slot) = controller.snapshot_selected else {
        return text("Select a slot to save the current mix into it, rename it or delete it.")
            .size(14)
            .into();
    };
    let stored = controller
        .snapshot_names
        .get(slot as usize)
        .and_then(|n| n.as_deref());
    let draft = controller.snapshot_name_draft.as_str();
    let has_draft = !draft.trim().is_empty();

    let name_input = text_input("Snapshot name", draft)
        .on_input(InterfaceMessage::SnapshotNameInput)
        .size(14)
        .padding(8)
        .width(Fill);

    let save = button(
        text(if stored.is_some() { "Overwrite with current mix" } else { "Save current mix" })
            .size(14),
    )
    .on_press_maybe(has_draft.then(|| InterfaceMessage::SnapshotSave(slot, draft.to_string())))
    .padding([8, 16])
    .style(button::primary);

    let mut actions = row![save].spacing(8).align_y(Center);

    if let Some(name) = stored {
        let rename = button(text("Rename").size(14))
            .on_press_maybe(
                (has_draft && draft != name)
                    .then(|| InterfaceMessage::SnapshotRename(slot, draft.to_string())),
            )
            .padding([8, 16])
            .style(button::secondary);
        actions = actions.push(rename).push(Space::new().width(Fill));
        if controller.snapshot_delete_armed {
            actions = actions
                .push(
                    button(text("Cancel").size(14))
                        .on_press(InterfaceMessage::SnapshotDeleteArm(false))
                        .padding([8, 16])
                        .style(button::secondary),
                )
                .push(
                    button(text(format!("Delete \"{}\"", name)).size(14))
                        .on_press(InterfaceMessage::SnapshotDelete(slot))
                        .padding([8, 16])
                        .style(button::danger),
                );
        } else {
            actions = actions.push(
                button(text("Delete").size(14))
                    .on_press(InterfaceMessage::SnapshotDeleteArm(true))
                    .padding([8, 16])
                    .style(button::danger),
            );
        }
    }

    column![
        text(format!("Slot {:02}", slot + 1)).size(16),
        name_input,
        actions,
    ]
    .spacing(8)
    .width(Fill)
    .into()
}
