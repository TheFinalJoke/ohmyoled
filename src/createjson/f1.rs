use crate::createjson::tui::field::{FieldDef, FieldKind};

/// TUI form schema. The constant `sport: "f1"` is injected in
/// `form_module::section_to_value`. F1 needs no other config.
pub fn fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new(
            "offseason_display_days",
            "Offseason display days",
            "Days after the last race to keep showing the reigning-champion / \"OFFSEASON\" card before going fully quiet. 0 = never show.",
            FieldKind::Number { default: 7, min: 0, max: 365 },
        ),
        FieldDef::new(
            "cache_ttl_secs",
            "Cache TTL (secs)",
            super::CACHE_TTL_HELP,
            FieldKind::CacheTtl { default_secs: None },
        ),
    ]
}
