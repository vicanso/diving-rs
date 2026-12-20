//! Flat hairline panels, semantic badges, opcode/op pills, size bars, skeletons, and splits.

use nsh_base::text_view::PartStyle;
use nsh_base::{
    CollapsibleElement, DataTable, DataTableApi, DataTableClasses, DataTableStyles,
    TableBodyElement, TableCellElement, TableElement, TableHeadElement, TableHeaderElement,
    TableRowElement, TitleBarElement, collapsible, data_table, h_resizable, progress,
    resizable_panel, table, table_body, table_cell, table_head, table_header, table_row, theme,
    title_bar,
};
pub use nsh_base::{
    DataTableAlign, DataTableCell, DataTableColumn, DataTableColumnPress, DataTableElement,
    DataTablePress, DataTableRows, DataTableSelection, DataTableSort, DataTableSortDirection,
};
use nsh_core::element::{ComponentRef, StyleRefinement};
use nsh_core::prelude::*;

use crate::ui::icons::{IconName, ui_icon};
use crate::ui::motion::{FAST, dur, panel_spring};
use crate::ui::theme::{
    border_strong, danger, danger_soft, font_mono_family, info, info_soft, is_terminal, op_bg,
    op_color, opcode_bg, opcode_color, radius_control, radius_inset, radius_lg, size_bar_fill,
    size_bar_track, success, success_soft, surface_active, treemap_slot, warning, warning_soft,
};
use crate::ui::typography::{typo_body, typo_micro_label, typo_section_label};

/// Semantic tone for `ui_badge`. Defaults to `Neutral`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BadgeTone {
    #[default]
    Neutral,
    Success,
    Warning,
    Danger,
    Info,
}

/// Dockerfile instruction categories matching `DESIGN.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerOpcodeKind {
    From,
    Run,
    Copy,
    Cmd,
    Meta,
}

impl LayerOpcodeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::From => "FROM",
            Self::Run => "RUN",
            Self::Copy => "COPY",
            Self::Cmd => "CMD",
            Self::Meta => "META",
        }
    }
}

/// File operation categories, always paired with `+`, `~`, or `−` symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOpKind {
    Added,
    Modified,
    Removed,
}

impl FileOpKind {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Added => "+",
            Self::Modified => "~",
            Self::Removed => "−",
        }
    }

    pub fn accessible_label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Modified => "Modified",
            Self::Removed => "Removed",
        }
    }
}

fn build_panel(
    title: Option<Reactive<SharedString>>,
    header_extra: Option<AnyElement>,
    content: impl IntoElement,
) -> impl IntoElement {
    view()
        .rounded(radius_lg)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .overflow_hidden()
        .when(title.is_some() || header_extra.is_some(), |el| {
            el.child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_3p5()
                    .py_2()
                    .border_b_1()
                    .border_color(move || theme().border)
                    .when_some(title, |row, heading| {
                        row.child(
                            typo_section_label(text(heading))
                                .role(AccessibilityRole::Header)
                                .text_color(move || theme().card_foreground),
                        )
                    })
                    .when_some(header_extra, |row, extra| row.child(extra)),
            )
        })
        .child(view().p_3p5().child(content))
}

/// Flat hairline container panel (no drop shadows; single outer radius).
pub fn ui_panel(
    title: Option<SharedString>,
    header_extra: Option<AnyElement>,
    content: impl IntoElement,
) -> impl IntoElement {
    build_panel(
        title.map(IntoReactive::into_reactive),
        header_extra,
        content,
    )
}

/// Flat hairline container panel with a reactive heading label (for localized sections).
pub fn ui_panel_titled(
    title: impl IntoReactive<SharedString>,
    header_extra: Option<AnyElement>,
    content: impl IntoElement,
) -> impl IntoElement {
    build_panel(Some(title.into_reactive()), header_extra, content)
}

fn badge_fg(tone: BadgeTone) -> AdaptiveColor {
    match tone {
        BadgeTone::Neutral => theme().muted_foreground,
        BadgeTone::Success => success(),
        BadgeTone::Warning => warning(),
        BadgeTone::Danger => danger(),
        BadgeTone::Info => info(),
    }
}

fn badge_bg(tone: BadgeTone) -> AdaptiveColor {
    match tone {
        BadgeTone::Neutral => theme().muted,
        BadgeTone::Success => success_soft(),
        BadgeTone::Warning => warning_soft(),
        BadgeTone::Danger => danger_soft(),
        BadgeTone::Info => info_soft(),
    }
}

/// Small tonal semantic badge without heavy outer borders.
pub fn ui_badge(label: impl IntoReactive<SharedString>, tone: BadgeTone) -> impl IntoElement {
    view()
        .px_1p5()
        .py_0p5()
        .rounded(radius_inset)
        .bg(move || badge_bg(tone))
        .child(typo_micro_label(text(label)).text_color(move || badge_fg(tone)))
}

/// Monospace Dockerfile instruction pill (`FROM` / `RUN` / `COPY` / `CMD` / `META`).
pub fn ui_opcode_pill(kind: LayerOpcodeKind) -> impl IntoElement {
    view()
        .w(px(42.0))
        .py_0p5()
        .items_center()
        .justify_center()
        .rounded(radius_inset)
        .bg(move || opcode_bg(kind))
        .child(
            text(kind.label())
                .text_xs()
                .font_family(font_mono_family())
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || opcode_color(kind)),
        )
}

/// File operation badge encoding state with both symbol (`+`/`~`/`−`) and semantic color.
pub fn ui_status_badge(kind: FileOpKind) -> impl IntoElement {
    view()
        .w(px(22.0))
        .py_0p5()
        .items_center()
        .justify_center()
        .rounded(radius_inset)
        .bg(move || op_bg(kind))
        .label(kind.accessible_label())
        .child(
            text(kind.symbol())
                .text_xs()
                .font_family(font_mono_family())
                .font_weight(FontWeight::BOLD)
                .text_color(move || op_color(kind)),
        )
}

fn render_size_bar<F>(ratio: f32, width: Points, fill: F) -> impl IntoElement
where
    F: Fn() -> AdaptiveColor + 'static,
{
    let clamped = ratio.clamp(0.0, 1.0);
    view()
        .w(width)
        .h(px(6.0))
        .rounded_full()
        .bg(size_bar_track)
        .overflow_hidden()
        .accessibility_elements_hidden(true)
        .child(view().h_full().w(relative(clamped)).rounded_full().bg(fill))
}

/// Horizontal proportional micro-bar used in LayerTimeline and FileTree rows.
pub fn ui_size_bar(ratio: f32, width: Points) -> impl IntoElement {
    let clamped = ratio.clamp(0.0, 1.0);
    render_size_bar(clamped, width, move || size_bar_fill(clamped))
}

/// Horizontal proportional micro-bar tinted with the matching Treemap layer slot color.
pub fn ui_treemap_size_bar(ratio: f32, width: Points, color_slot: usize) -> impl IntoElement {
    render_size_bar(ratio, width, move || treemap_slot(color_slot))
}

/// Single hairline horizontal separator owned by its container.
pub fn ui_separator() -> impl IntoElement {
    view()
        .h(px(1.0))
        .w_full()
        .bg(move || theme().border)
        .accessibility_elements_hidden(true)
}

/// Centered empty-state panel with icon, message, and optional recovery action.
pub fn ui_empty_state(
    icon: IconName,
    title: impl IntoReactive<SharedString>,
    description: impl IntoReactive<SharedString>,
    action: Option<AnyElement>,
) -> impl IntoElement {
    view()
        .flex_col()
        .items_center()
        .justify_center()
        .p_8()
        .gap_3()
        .child(
            view()
                .size(px(40.0))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(move || theme().muted)
                .child(ui_icon(icon, px(20.0), move || theme().muted_foreground)),
        )
        .child(
            typo_body(text(title))
                .text_center()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(
            text(description)
                .text_center()
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .when_some(action, |col, btn| col.child(btn))
}

/// Static placeholder block while genuinely awaiting content.
pub fn ui_skeleton(width: Points, height: Points) -> impl IntoElement {
    view()
        .w(width)
        .h(height)
        .rounded(radius_inset)
        .bg(move || theme().muted)
        .accessibility_elements_hidden(true)
}

/// Determinate or indeterminate linear progress bar built over `nsh_base::progress`.
pub fn ui_progress_bar(
    value: impl IntoReactive<f32>,
    indeterminate: impl IntoReactive<bool>,
    accessibility_label: impl Into<SharedString>,
) -> impl IntoElement {
    let value = value.into_reactive();
    let indeterminate = indeterminate.into_reactive();
    progress()
        .value(move || value.get())
        .indeterminate(move || indeterminate.get())
        .accessibility_label(accessibility_label.into())
        .w_full()
        .track_style(|s| {
            s.h(px(6.0))
                .w_full()
                .rounded_full()
                .bg(size_bar_track)
                .overflow_hidden()
        })
        .indicator_style(|s| {
            s.h_full()
                .rounded_full()
                .bg(move || theme().primary)
                .transition_all()
                .duration(move || dur(FAST))
        })
}

/// Two-pane horizontal resizable workspace split with themed hairline divider.
pub fn ui_resizable_split(
    left_initial: Points,
    left_min: Points,
    left_max: Points,
    left_pane: impl IntoElement,
    right_pane: impl IntoElement,
    on_resize: impl Fn(&Vec<Points>) + 'static,
) -> impl IntoElement {
    h_resizable()
        .handle_style(|s| {
            s.w(px(1.0))
                .bg(move || theme().border)
                .group_hover(|s| s.w(px(2.0)).bg(border_strong))
                .group_active(|s| s.w(px(2.0)).bg(move || theme().primary))
        })
        .handle_accessibility_label("Resize sidebar panel")
        .on_resize(on_resize)
        .child(
            resizable_panel()
                .size(left_initial)
                .size_range(left_min..left_max)
                .child(left_pane),
        )
        .child(resizable_panel().child(right_pane))
}

/// Native window title bar (`nsh_base::title_bar`) handling platform control insets and drag.
///
/// Apply any extra horizontal padding inside `content` rather than directly on the returned
/// element so `title_bar`'s dynamic left/right insets are never overwritten.
pub fn ui_title_bar(content: impl IntoElement) -> TitleBarElement {
    title_bar().h(px(48.0)).w_full().child(
        view()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex_row()
            .items_center()
            .child(content),
    )
}

/// Spring-animated collapsible region wrapping `nsh_base::collapsible`.
pub fn ui_collapsible<F, E>(
    open: impl IntoReactive<bool>,
    reveal: bool,
    content: F,
) -> CollapsibleElement
where
    F: Fn() -> E + 'static,
    E: IntoElement + 'static,
{
    let open = open.into_reactive();
    collapsible()
        .open(move || open.get())
        .reveal(reveal)
        .reveal_spring(Some(panel_spring()))
        .content(content())
}

/// Accessible static table container (`nsh_base::table`).
pub fn ui_table(accessibility_label: impl Into<SharedString>) -> TableElement {
    table()
        .accessibility_label(accessibility_label.into())
        .flex_col()
}

/// Table header group (`nsh_base::table_header`).
pub fn ui_table_header() -> TableHeaderElement {
    table_header().flex_col()
}

/// Table body group (`nsh_base::table_body`).
pub fn ui_table_body() -> TableBodyElement {
    table_body().flex_col()
}

/// Table row (`nsh_base::table_row`) aligned to vertical center by default.
pub fn ui_table_row() -> TableRowElement {
    table_row().items_center()
}

/// Table column header cell (`nsh_base::table_head`).
pub fn ui_table_head() -> TableHeadElement {
    table_head()
}

/// Table data cell (`nsh_base::table_cell`).
pub fn ui_table_cell() -> TableCellElement {
    table_cell()
}

fn data_table_part(s: StyleRefinement) -> PartStyle {
    PartStyle(s.into())
}

/// Imperative handle for a [`ui_data_table`] instance.
#[derive(Clone, Copy)]
pub struct DataTableHandle(ComponentRef<DataTable>);

impl Default for DataTableHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl DataTableHandle {
    /// Creates an unbound [`DataTableHandle`] tied to the current reactive owner.
    pub fn new() -> Self {
        Self(component_ref::<DataTable>())
    }

    /// Attaches this handle to `table`.
    pub fn attach(&self, table: DataTableElement) -> DataTableElement {
        table.component_ref(&self.0)
    }

    /// Scrolls row `row` into view without animation.
    pub fn scroll_to_row(&self, row: u32) {
        if let Some(api) = self.0.api::<DataTableApi>() {
            api.scroll_to_row(row, Some(false));
        }
    }
}

/// Constructs a non-movable [`DataTableColumn`] with `key` and localized `title`.
pub fn ui_data_column(
    key: impl Into<SharedString>,
    title: impl Into<SharedString>,
) -> DataTableColumn {
    let mut col = DataTableColumn::default();
    col.key = key.into();
    col.title = Some(title.into());
    col.movable = Some(false);
    col
}

/// Creates a row-level [`DataTableSelection`] for `row`.
pub fn data_table_row_selection(row: u32) -> DataTableSelection {
    let mut sel = DataTableSelection::default();
    sel.row = Some(row);
    sel
}

/// Cycles column sorting for `key`: `None -> Ascending -> Descending -> None`.
pub fn next_data_table_sort(
    current: Option<&DataTableSort>,
    key: impl Into<SharedString>,
) -> Option<DataTableSort> {
    let key = key.into();
    let direction = match current {
        Some(sort) if sort.key == key => match sort.direction {
            DataTableSortDirection::Ascending => DataTableSortDirection::Descending,
            DataTableSortDirection::Descending => return None,
        },
        _ => DataTableSortDirection::Ascending,
    };
    let mut next = DataTableSort::default();
    next.key = key;
    next.direction = direction;
    Some(next)
}

/// Styled virtualized data table wrapping `nsh_base::data_table` with semantic tokens
/// for Desktop/Web and compact `Idiom::Terminal` rows.
pub fn ui_data_table(accessibility_label: impl Into<SharedString>) -> DataTableElement {
    let terminal = is_terminal();
    let mut styles = DataTableStyles::default();
    styles.root = Some(data_table_part(if terminal {
        StyleRefinement::default().bg(move || theme().card)
    } else {
        StyleRefinement::default()
            .rounded(radius_control)
            .border_1()
            .border_color(move || theme().border)
            .bg(move || theme().card)
    }));
    styles.header = Some(data_table_part({
        let base = StyleRefinement::default().bg(move || theme().muted);
        if terminal {
            base
        } else {
            base.border_b_1().border_color(move || theme().border)
        }
    }));
    styles.header_cell = Some(data_table_part({
        let base = StyleRefinement::default()
            .text_color(move || theme().muted_foreground)
            .font_weight(FontWeight::SEMIBOLD);
        if terminal { base.px_1() } else { base.px_3() }
    }));
    styles.header_cell_sorted = Some(data_table_part(
        StyleRefinement::default().text_color(move || theme().foreground),
    ));
    if !terminal {
        styles.resize_handle = Some(data_table_part(
            StyleRefinement::default().bg(move || theme().border.opacity(0.6)),
        ));
    }
    styles.row = Some(data_table_part({
        let base = StyleRefinement::default().bg(move || theme().card);
        if terminal {
            base
        } else {
            base.border_b_1()
                .border_color(move || theme().border.opacity(0.45))
        }
    }));
    styles.row_hover = Some(data_table_part(
        StyleRefinement::default().bg(move || theme().accent),
    ));
    styles.row_selected = Some(data_table_part(
        StyleRefinement::default().bg(surface_active),
    ));
    styles.cell = Some(data_table_part({
        let base = StyleRefinement::default().text_color(move || theme().foreground);
        if terminal { base.px_1() } else { base.px_3() }
    }));
    styles.empty = Some(data_table_part(
        StyleRefinement::default()
            .items_center()
            .justify_center()
            .p_4()
            .text_color(move || theme().muted_foreground),
    ));

    let mut classes = DataTableClasses::default();
    classes.sort_ascending = Some("selected:text-primary".into());
    classes.sort_descending = Some("selected:text-primary".into());
    classes.sort_indicator = Some("text-muted-foreground ml-1".into());

    data_table()
        .accessibility_label(accessibility_label.into())
        .font_size(px(12.0))
        .row_height(px(30.0))
        .header_height(Some(px(28.0)))
        .row_selectable(true)
        .column_selectable(false)
        .row_header(false)
        .movable_columns(false)
        .resizable_columns(true)
        .styles(styles)
        .classes(classes)
        .when(!terminal, |el| {
            el.focus_within(|s| s.border_color(move || theme().ring))
        })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use nsh_engine::{EngineConfig, Environment, Idiom, Os, Points, Size};
    use nsh_testing::{Headless, windowed_root};

    use super::*;
    use crate::ui::app_tokens;

    #[derive(Clone, PartialEq, Eq)]
    struct SampleRow {
        name: &'static str,
        size: u64,
    }

    #[component]
    fn DataTableHarness() -> impl IntoElement {
        let sort = signal(None::<DataTableSort>);
        let selected = signal(None::<DataTableSelection>);
        let activated = signal(None::<SharedString>);

        let rows = computed(move || {
            let mut items = vec![
                SampleRow {
                    name: "zeta",
                    size: 100,
                },
                SampleRow {
                    name: "alpha",
                    size: 300,
                },
            ];
            if let Some(s) = sort.get() {
                match s.key.as_str() {
                    "name" => items.sort_by_key(|a| a.name),
                    "size" => items.sort_by_key(|a| a.size),
                    _ => {}
                }
                if s.direction == DataTableSortDirection::Descending {
                    items.reverse();
                }
            }
            items
        });

        let table_rows = computed(move || {
            rows.with(|list| {
                DataTableRows::new(list.len())
                    .texts("name", list.iter().map(|r| r.name))
                    .texts("size", list.iter().map(|r| format!("{} B", r.size)))
            })
        });

        view()
            .w_full()
            .h_full()
            .flex_col()
            .gap_2()
            .child(text(move || {
                format!(
                    "Activated={}",
                    activated
                        .get()
                        .unwrap_or_else(|| SharedString::from("none"))
                )
            }))
            .child(
                ui_data_table("Sample table")
                    .flex_1()
                    .min_h(px(0.0))
                    .columns({
                        let mut c_name = ui_data_column("name", "Name");
                        c_name.sortable = true;
                        c_name.grow = Some(1.0);
                        let mut c_size = ui_data_column("size", "Size");
                        c_size.sortable = true;
                        c_size.align = DataTableAlign::End;
                        c_size.width = Some(px(90.0));
                        vec![c_name, c_size]
                    })
                    .data(move || table_rows.get())
                    .sort(move || sort.get())
                    .selection(move || selected.get())
                    .on_sort_change(move |next: &Option<DataTableSort>| sort.set(next.clone()))
                    .on_column_press(move |press: &DataTableColumnPress| {
                        let key = if press.column == 0 { "name" } else { "size" };
                        let next =
                            sort.with_untracked(|cur| next_data_table_sort(cur.as_ref(), key));
                        sort.set(next);
                    })
                    .on_selection_change(move |next: &Option<DataTableSelection>| {
                        selected.set(*next);
                    })
                    .on_row_activate(move |row: &u32| {
                        let picked = rows.with_untracked(|list| {
                            list.get(*row as usize).map(|r| SharedString::from(r.name))
                        });
                        activated.set(picked);
                    }),
            )
    }

    #[test]
    fn data_table_sort_cycle_helper_transitions() {
        let s1 = next_data_table_sort(None, "size").expect("ascending");
        assert_eq!(s1.key.as_str(), "size");
        assert_eq!(s1.direction, DataTableSortDirection::Ascending);

        let s2 = next_data_table_sort(Some(&s1), "size").expect("descending");
        assert_eq!(s2.direction, DataTableSortDirection::Descending);

        assert_eq!(next_data_table_sort(Some(&s2), "size"), None);
        let switched = next_data_table_sort(Some(&s1), "name").expect("new column ascending");
        assert_eq!(switched.key.as_str(), "name");
        assert_eq!(switched.direction, DataTableSortDirection::Ascending);
    }

    #[test]
    fn data_table_exposes_grid_roles_sorts_and_activates_on_desktop() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(720.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<DataTableHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start DataTableHarness");
        app.wait_for_within("zeta", Duration::from_secs(2))
            .expect("initial rows mounted");
        assert_eq!(app.screen().count("role:grid"), Ok(1));
        assert_eq!(app.screen().count("role:columnheader"), Ok(2));
        assert_eq!(app.screen().count("role:cell"), Ok(4));

        // Sort ascending by Name: alpha above zeta.
        app.press("Name").expect("sort Name ascending");
        app.wait_until("alpha before zeta", Duration::from_secs(2), |s| {
            matches!(
                (s.layout("text:alpha"), s.layout("text:zeta")),
                (Ok(Some(a)), Ok(Some(z))) if a.bounds.origin.y.0 < z.bounds.origin.y.0
            )
        })
        .expect("Name ascending sorted");

        // Select first row via press and activate with Enter.
        app.press("text:alpha").expect("select alpha");
        app.press_key("enter").expect("activate selected row");
        app.wait_for_within("Activated=alpha", Duration::from_secs(2))
            .expect("Enter activates selected row");
    }

    #[test]
    fn data_table_renders_and_sorts_in_terminal_idiom() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Terminal,
                ..Default::default()
            },
            viewport: Size::new(Points(800.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<DataTableHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start terminal DataTableHarness");
        app.wait_for_within("zeta", Duration::from_secs(2))
            .expect("terminal rows mounted");
        assert_eq!(app.screen().count("role:grid"), Ok(1));
        app.press("Name").expect("sort Name in terminal");
        app.wait_for_within("▲", Duration::from_secs(2))
            .expect("terminal sort glyph shown");
    }
}
