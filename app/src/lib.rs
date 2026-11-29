//! Thin Native Shell (`nsh`) host wrapper re-exporting [`diving_ui`].

pub use diving_ui::*;
use nsh_core::prelude::*;

/// The app's UI set (`nsh.json` `"rust"`): what a TSX entry may import from
/// `diving/native`.
#[native_module("diving/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
    #[cfg(debug_assertions)]
    registry.register::<UiGallery>();
}

#[cfg(test)]
mod tests {
    #[test]
    fn app_theme_json_matches_diving_ui() {
        assert_eq!(include_str!("../theme.json"), diving_ui::ui::THEME_JSON);
    }
}
