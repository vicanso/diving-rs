//! App-owned styled component library built over `nsh_base`.
//!
//! Feature modules (`features/*`) must compose UI strictly from this module
//! and `nsh_core` layout primitives (`view`, `text`, `scroll`, `list`).

pub mod button;
pub mod code;
pub mod controls;
pub mod data;
#[cfg(debug_assertions)]
pub mod gallery;
pub mod icons;
pub mod input;
pub mod motion;
pub mod overlay;
pub mod tabs;
pub mod theme;
pub mod typography;

pub use button::{
    ButtonVariant, UiSize, ui_action_card, ui_button, ui_disclosure_button, ui_icon_button,
    ui_image_pill_button, ui_link, ui_menu_trigger_icon, ui_menu_trigger_icon_with_dot,
    ui_recent_item, ui_selectable_row_button, ui_sidebar_item, ui_table_sort_header,
};
pub use code::{
    ui_archive_viewer, ui_code_snippet, ui_code_viewer, ui_diff_viewer, ui_hex_viewer,
    ui_image_stage, ui_markdown_viewer, ui_structured_viewer,
};
pub use controls::{
    SegmentOption, ui_borderless_select, ui_checkbox, ui_number_input, ui_segmented, ui_select,
    ui_switch, ui_toggle, ui_toggle_group, ui_toolbar, ui_toolbar_group, ui_toolbar_separator,
};
pub use data::{
    BadgeTone, DataTableAlign, DataTableCell, DataTableColumn, DataTableColumnPress,
    DataTableElement, DataTableHandle, DataTablePress, DataTableRows, DataTableSelection,
    DataTableSort, DataTableSortDirection, FileOpKind, LayerOpcodeKind, data_table_row_selection,
    next_data_table_sort, ui_badge, ui_collapsible, ui_data_column, ui_data_table, ui_empty_state,
    ui_opcode_pill, ui_panel, ui_panel_titled, ui_progress_bar, ui_resizable_split, ui_separator,
    ui_size_bar, ui_skeleton, ui_status_badge, ui_table, ui_table_body, ui_table_cell,
    ui_table_head, ui_table_header, ui_table_row, ui_title_bar, ui_treemap_size_bar,
};
#[cfg(debug_assertions)]
pub use gallery::{UiGallery, ui_gallery};
pub use icons::{IconName, file_kind_icon, ui_file_icon, ui_icon, ui_spinner};
pub use input::{
    InputEscape, InputSubmit, ui_bare_input_with_ref, ui_field, ui_input, ui_input_with_ref,
    ui_password_input, ui_password_input_with_submit, ui_search_input, ui_search_input_with_escape,
};
pub use motion::{
    animate_layout_fast, animate_layout_panel, entering_card_motion, fade_dur, theme_dur,
};
pub use nsh_base::{SelectItem, theme};
pub use nsh_core::geometry::Axis;
pub use overlay::{
    Anchor, BannerTone, CommandItem, SwipeDirection, ToastManager, ToastMotion, ToastOptions,
    ToastStackState, ToastTransitionStatus, format_shortcut_hint, ui_banner, ui_bottom_sheet,
    ui_check_menu_item, ui_command_palette, ui_conditional_tooltip, ui_confirm_destructive,
    ui_context_menu, ui_destructive_menu_item, ui_dialog, ui_inspector_drawer, ui_menu,
    ui_menu_item, ui_menu_separator, ui_popover, ui_popover_controlled, ui_sheet, ui_toast,
    ui_toast_stack, ui_tooltip,
};
pub use tabs::{TabOption, ui_tabs};
pub use theme::{
    THEME_JSON, app_tokens, apply_frosted_header, apply_frosted_sheet_surface,
    apply_frosted_sidebar, apply_scroll_edge_fade_horizontal_end, apply_scroll_edge_fade_vertical,
    border_strong, danger, danger_soft, diverge_down, diverge_up, file_kind_color,
    font_mono_family, frosted_popover_style, header_glass, info, info_soft, is_terminal,
    macos_menu_popup_props, macos_popover_popup_props, popover_glass, radius_control, radius_inset,
    radius_lg, register_fonts, sheet_glass, sidebar_glass, specular_edge, success, success_soft,
    surface_active, surface_elevated, surface_subtle, switch_thumb, switch_track, text_tertiary,
    treemap_ink, treemap_slot, warning, warning_soft, windows_popup_props,
};
pub use typography::{
    typo_body, typo_display, typo_heading, typo_micro_label, typo_mono_data, typo_section_label,
};
