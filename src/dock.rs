//! The "Restreamer" dock: a status line, the channel/egress table, the
//! action buttons and a collapsible connection form.
//!
//! # Widget lifetime
//!
//! qtrs wrappers keep Rust-side state (signal closures, layouts) that
//! assumes their widgets are alive when the wrappers drop. OBS deletes the
//! dock with its main window, so [`release`] drops the wrappers on
//! `Event::Exit` (before that happens) and [`leak`] forgets them if the
//! module unloads without an `Exit`.
//!
//! Layouts own the widgets added to them, so the widgets the plugin reads
//! or updates later are looked up once by object name after building and
//! kept. Only widgets without connected signals are looked up: dropping a
//! looked-up wrapper disconnects every signal of its widget.

use std::cell::RefCell;

use obs_rs::frontend::{self, OwnedQtPtr};
use qtrs::{
    AsWidget, FoundWidget, GridLayout, GroupBox, HBoxLayout, Label, LineEdit, PushButton,
    TableWidget, Timer, VBoxLayout, Widget, WidgetKind,
};

use crate::view::{COLUMNS, Row};
use crate::{LOG_PREFIX, state};

const DOCK_ID: &str = "obs-restreamer";
const DOCK_TITLE: &str = "Restreamer";
/// How often the dock asks for fresh state while it is shown or OBS is
/// live. Core has no event stream, so this is a poll.
const REFRESH_MS: i32 = 3000;
/// `QLineEdit::Password`.
const ECHO_PASSWORD: i32 = 2;
/// `QAbstractItemView::SingleSelection` (qtrs' `SINGLE_SELECTION` is 0,
/// which is Qt's `NoSelection`).
const QT_SINGLE_SELECTION: i32 = 1;
const ALERT_STYLE: &str = "QLabel#status { color: #e5484d; font-weight: bold; }";

/// Looked-up handles first: field order is drop order, and they must go
/// before the layouts that own their widgets, which go before the root.
struct DockUi {
    _timer: Timer,
    status: Label,
    table: TableWidget,
    url: LineEdit,
    username: LineEdit,
    password: LineEdit,
    settings_box: Widget,
    _layouts: Layouts,
    root: Widget,
}

/// Every layout the dock creates, kept alive with it.
struct Layouts {
    _form: GridLayout,
    _form_buttons: HBoxLayout,
    _actions: HBoxLayout,
    _more: HBoxLayout,
    _main: VBoxLayout,
}

thread_local! {
    // Qt widgets are UI-thread-only; every access happens on that thread.
    static DOCK: RefCell<Option<DockUi>> = const { RefCell::new(None) };
}

fn button(text: &str, action: impl Fn() + 'static) -> PushButton {
    PushButton::new(text).on_clicked(action).build()
}

/// A row of `buttons` in its own widget.
fn button_row(buttons: Vec<PushButton>) -> (Widget, HBoxLayout) {
    let row = Widget::new().build();
    let mut layout = HBoxLayout::with_parent(&row);
    layout.set_contents_margins(0, 0, 0, 0);
    for button in buttons {
        layout.add(button);
    }
    (row, layout)
}

fn named<T: AsWidget>(widget: T, name: &str) -> T {
    widget.set_object_name(name);
    widget
}

/// The connection form, hidden until the gear button is pressed (shown at
/// once when nothing is configured).
fn settings_form() -> (GroupBox, GridLayout, HBoxLayout) {
    let group = named(GroupBox::new("Connection").build(), "settings");
    let mut grid = GridLayout::with_parent(&group);
    let url = named(LineEdit::new("").build(), "url");
    let password = named(
        LineEdit::new("").echo_mode(ECHO_PASSWORD).build(),
        "password",
    );
    grid.add(
        Label::new("Server URL (http://host:port)").build(),
        0,
        0,
        1,
        1,
    );
    grid.add(url, 0, 1, 1, 1);
    grid.add(Label::new("Username").build(), 1, 0, 1, 1);
    grid.add(named(LineEdit::new("").build(), "username"), 1, 1, 1, 1);
    grid.add(Label::new("Password").build(), 2, 0, 1, 1);
    grid.add(password, 2, 1, 1, 1);
    let (buttons, buttons_layout) = button_row(vec![
        button("Save and connect", state::save_settings),
        button("Test connection", state::test_connection),
    ]);
    grid.add(buttons, 3, 0, 1, 2);
    (group, grid, buttons_layout)
}

fn build() -> Option<DockUi> {
    let mut root = Widget::new().build();
    let mut main = VBoxLayout::with_parent(&root);

    main.add(named(Label::new("Not connected.").build(), "status"));

    let table = named(TableWidget::new(0, 4).build(), "rows");
    table.set_horizontal_header_labels(&COLUMNS);
    table.set_selection_behavior(qtrs::tablewidget::SELECT_ROWS);
    table.set_selection_mode(QT_SINGLE_SELECTION);
    main.add(table);

    let (actions, actions_layout) = button_row(vec![
        button("Start", || {
            state::command(restreamer::Command::Start);
        }),
        button("Stop", || {
            state::command(restreamer::Command::Stop);
        }),
        button("Restart", || {
            state::command(restreamer::Command::Restart);
        }),
    ]);
    main.add(actions);
    let (more, more_layout) = button_row(vec![
        button("Use for OBS", state::use_for_obs),
        button("With OBS on/off", state::toggle_automation),
        button("Preview", state::preview),
        button("Refresh", state::refresh),
        button("⚙", toggle_settings),
    ]);
    main.add(more);

    let (form, form_layout, form_buttons) = settings_form();
    main.add(form);

    let timer = Timer::new(REFRESH_MS).on_timeout(state::tick).build();
    // OBS reparents the root into its QDockWidget and owns it from here on.
    root.set_has_parent();
    let find = |kind, name| root.find(kind, name);
    let (
        Some(FoundWidget::Label(status)),
        Some(FoundWidget::TableWidget(table)),
        Some(FoundWidget::LineEdit(url)),
        Some(FoundWidget::LineEdit(username)),
        Some(FoundWidget::LineEdit(password)),
        Some(FoundWidget::Widget(settings_box)),
    ) = (
        find(WidgetKind::Label, "status"),
        find(WidgetKind::TableWidget, "rows"),
        find(WidgetKind::LineEdit, "url"),
        find(WidgetKind::LineEdit, "username"),
        find(WidgetKind::LineEdit, "password"),
        find(WidgetKind::Any, "settings"),
    )
    else {
        log::error!("{LOG_PREFIX} dock widgets not found by name; the dock is not added");
        return None;
    };
    Some(DockUi {
        _timer: timer,
        status,
        table,
        url,
        username,
        password,
        settings_box,
        _layouts: Layouts {
            _form: form_layout,
            _form_buttons: form_buttons,
            _actions: actions_layout,
            _more: more_layout,
            _main: main,
        },
        root,
    })
}

/// Builds the dock and hands it to OBS.
pub fn register() {
    let Some(ui) = build() else { return };
    // SAFETY: `root` is a live QWidget created on the UI thread, and
    // `set_has_parent` in `build` stops qtrs from deleting it, so OBS becomes
    // its only owner.
    let widget = unsafe { OwnedQtPtr::from_raw(ui.root.widget_ptr().cast()) };
    match frontend::add_dock_by_id(DOCK_ID, DOCK_TITLE, widget) {
        Ok(true) => DOCK.set(Some(ui)),
        Ok(false) => log::warn!("{LOG_PREFIX} a dock with id {DOCK_ID} already exists"),
        Err(err) => log::error!("{LOG_PREFIX} invalid dock id or title: {err}"),
    }
}

fn with_ui<R>(f: impl FnOnce(&mut DockUi) -> R) -> Option<R> {
    DOCK.with_borrow_mut(|dock| dock.as_mut().map(f))
}

/// Shows `text` in the status line; `alert` makes it red and bold.
pub fn set_status(text: &str, alert: bool) {
    with_ui(|ui| {
        ui.status.set_text(text);
        ui.root
            .set_style_sheet(if alert { ALERT_STYLE } else { "" });
    });
}

/// Replaces the table contents, keeping the selected row index.
pub fn show_rows(rows: &[Row]) {
    with_ui(|ui| {
        ui.table
            .set_row_count(i32::try_from(rows.len()).unwrap_or(i32::MAX));
        for (r, row) in (0..).zip(rows) {
            for (c, cell) in (0..).zip(&row.cells) {
                ui.table.set_item(r, c, cell);
            }
        }
    });
}

/// Index of the selected table row. Reads the selection, not the current
/// cell: selecting through accessibility tools (screen readers, UI
/// automation) does not move the current cell.
pub fn selected_row() -> Option<usize> {
    with_ui(|ui| {
        let row = ui.table.selected_rows().first().copied();
        row.and_then(|row| usize::try_from(row).ok())
    })
    .flatten()
}

/// Whether the dock is on screen (not closed, not a hidden tab).
pub fn is_visible() -> bool {
    with_ui(|ui| ui.root.is_visible()).unwrap_or(false)
}

/// The connection form's current text: URL, username, password.
pub fn form() -> Option<(String, String, String)> {
    with_ui(|ui| {
        ui.url.refresh_text();
        ui.username.refresh_text();
        ui.password.refresh_text();
        (
            ui.url.text().to_owned(),
            ui.username.text().to_owned(),
            ui.password.text().to_owned(),
        )
    })
}

/// Fills the connection form; shows it when no server is configured.
pub fn set_form(url: &str, username: &str, password: &str) {
    with_ui(|ui| {
        ui.url.set_text(url);
        ui.username.set_text(username);
        ui.password.set_text(password);
        ui.settings_box.set_visible(url.is_empty());
    });
}

fn toggle_settings() {
    with_ui(|ui| ui.settings_box.set_visible(ui.settings_box.is_hidden()));
}

/// Shows the connection form (Tools menu entry).
pub fn show_settings() {
    with_ui(|ui| ui.settings_box.set_visible(true));
}

/// Drops the Rust halves of the widgets while OBS's are still alive.
pub fn release() {
    DOCK.take();
}

/// Called from `obs_module_unload`: without an `Exit` event the widgets may
/// already be gone, so leak the wrappers instead of touching freed objects.
pub fn leak() {
    if let Some(ui) = DOCK.take() {
        std::mem::forget(ui);
    }
}
