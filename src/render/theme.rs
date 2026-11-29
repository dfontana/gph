use merman::diagram_theme::{
    DiagramTheme, DiagramThemeCompiler, SpecifiedWireV1, ThemeDesignPaintV1, ThemeDesignRuleV1,
    ThemeDesignStrokeV1, ThemeDesignStyleV1, ThemeDesignTokenValueV1, ThemePreset, ThemeRecipeV1,
    ThemeValueV1,
};

const SERIES: [&str; 6] = [
    "#286983", "#56949f", "#ea9d34", "#907aa9", "#d7827e", "#b4637a",
];

/// Borrow Merman's cross-family role bindings, not its preset colors. Keep the canvas token
/// opaque for objects that reference it; only the page itself should be transparent.
pub(super) fn rose_pine_dawn() -> Result<DiagramTheme, String> {
    let compiler = DiagramThemeCompiler::new();
    let mut recipe = compiler
        .export_preset(ThemePreset::EditorLight)
        .map_err(|e| e.to_string())?;
    let ThemeRecipeV1::Design { design } = &mut recipe else {
        return Err("expected an editable Merman theme".into());
    };
    for (name, token) in &mut design.tokens {
        // Retain structural tokens and links (e.g. gantt-text references text).
        let ThemeDesignTokenValueV1::Color(ThemeValueV1::Literal(color)) = &mut token.value else {
            continue;
        };
        let dawn = match name.as_str() {
            "canvas" | "edge-label-background" | "sequence-number-text" | "gantt-critical-text" => {
                "#faf4ed"
            }
            "surface" => "#fffaf3",
            "surface-alt" | "cluster-background" | "actor-background" | "mindmap-root-fill" => {
                "#f2e9e1"
            }
            "activation-background" | "note-background" => "#f4ede8",
            "gantt-excluded-period" => "#f2e9e1",
            "text"
            | "actor-text"
            | "gantt-active-text"
            | "note-text"
            | "packet-field-label-text"
            | "pie-text"
            | "category-text"
            | "mindmap-root-text" => "#575279",
            "subtle-text" => "#797593",
            "border" | "actor-border" | "activation-border" => "#cecacd",
            "line" | "accent" => "#286983",
            "cluster-border" => "#dfdad9",
            "note-border" => "#ea9d34",
            "gantt-critical" => "#b4637a",
            key => match key.split_once('.') {
                Some(("series" | "pie-series" | "category-fill", index)) => {
                    SERIES[index.parse::<usize>().map_err(|e| e.to_string())? % SERIES.len()]
                }
                Some(("task-label", _)) => "#575279",
                _ => return Err(format!("unmapped Merman color role: {key}")),
            },
        };
        *color = dawn.into();
    }
    // The reference preset has eight line-series slots. Repeat the original six-color cycle.
    if let Some(ThemeDesignTokenValueV1::Palette(ThemeValueV1::Literal(slots))) =
        design.tokens.get_mut("series").map(|t| &mut t.value)
    {
        slots.truncate(SERIES.len());
    }
    // Active, completed, and warning strokes have specific meanings in the Dawn Gantt
    // profile. Scope them to task variants; changing the shared accent would recolor charts.
    let paint = |color: &str| {
        SpecifiedWireV1::Value(ThemeValueV1::Literal(ThemeDesignPaintV1::Color(
            color.into(),
        )))
    };
    for (variant, fill, stroke) in [
        ("active", Some("#f4ede8"), "#286983"),
        ("success", Some("#56949f"), "#56949f"),
        ("warning", None, "#ea9d34"),
    ] {
        design.rules.push(ThemeDesignRuleV1 {
            family: Some("gantt".into()),
            target: "task".into(),
            variant: Some(variant.into()),
            ordinal: None,
            style: ThemeDesignStyleV1 {
                fill: fill.map_or(SpecifiedWireV1::Unspecified, paint),
                stroke: Some(ThemeValueV1::Literal(ThemeDesignStrokeV1 {
                    paint: paint(stroke),
                    ..Default::default()
                })),
                ..Default::default()
            },
        });
    }
    design.canvas.get_or_insert_with(Default::default).base = Some(ThemeValueV1::Literal(
        ThemeDesignPaintV1::Color("transparent".into()),
    ));
    compiler.compile_recipe(recipe).map_err(|e| e.to_string())
}
