pub mod files;

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::sync::{
    OnceLock,
    atomic::{AtomicU64, Ordering},
};

use clap::ValueEnum;
use merman::{
    OperationControl, ParseOptions, RenderOutput, RenderRequest, SvgRequest,
    diagram_theme::DiagramTheme,
    model::runtime::RuntimePolicy,
    svg::{
        SvgPipeline,
        export::{RasterOptions, RasterSizeLimit, svg_raster_plan},
    },
};

mod theme;

const PREVIEW_DIAGRAM_ID: &str = "gph-preview";
/// Default device-pixel scale for file PNG and JPEG exports.
const DEFAULT_FILE_RASTER_SCALE: f32 = 10.0;
/// Keep gph's existing 8192px side and 64M-pixel allocation ceilings. Merman 0.11's
/// default is 4096px, which would shrink ordinary 10x file exports.
const MAX_SIDE: u32 = 8192;
fn raster_options() -> RasterOptions {
    RasterOptions::default().with_size_limit(RasterSizeLimit::new(
        Some(MAX_SIDE),
        Some(MAX_SIDE),
        Some(u64::from(MAX_SIDE).pow(2)),
    ))
}

/// Clear space between a fitted preview diagram and the edge of its viewport.
const PREVIEW_EDGE_PADDING: u32 = 15;

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum OutputFormat {
    Svg,
    Png,
    #[value(alias = "jpg")]
    Jpeg,
    Pdf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RasterFormat {
    Png,
    Jpeg,
    Pdf,
}

/// Render `source` completely before atomically replacing `output`.
pub fn export(
    source: &str,
    output: &Path,
    requested_format: Option<OutputFormat>,
    scale: Option<f32>,
) -> Result<(), String> {
    let format = requested_format
        .or_else(|| {
            let extension = output.extension()?.to_str()?.to_ascii_lowercase();
            match extension.as_str() {
                "svg" => Some(OutputFormat::Svg),
                "png" => Some(OutputFormat::Png),
                "jpg" | "jpeg" => Some(OutputFormat::Jpeg),
                "pdf" => Some(OutputFormat::Pdf),
                _ => None,
            }
        })
        .ok_or_else(|| {
            format!(
                "cannot infer a format from '{}'; pass --format",
                output.display()
            )
        })?;
    if scale.is_some() && matches!(format, OutputFormat::Svg | OutputFormat::Pdf) {
        return Err("--scale only applies to PNG and JPEG file exports".to_string());
    }
    let renderer = Renderer::new()?;
    let scale = scale.unwrap_or(DEFAULT_FILE_RASTER_SCALE);
    let bytes = match format {
        OutputFormat::Svg => renderer.svg(source)?.into_bytes(),
        OutputFormat::Png => renderer.raster_with_scale(source, RasterFormat::Png, scale)?,
        OutputFormat::Jpeg => renderer.raster_with_scale(source, RasterFormat::Jpeg, scale)?,
        OutputFormat::Pdf => renderer.raster(source, RasterFormat::Pdf)?,
    };
    files::write_atomically(output, bytes)
        .map_err(|error| format!("cannot write '{}': {error}", output.display()))
}

static SVG_ID_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static SVG_PROCESS_NONCE: OnceLock<u64> = OnceLock::new();

/// The sole boundary between gph and Mermaid parsing, layout, and rendering.
pub struct Renderer {
    inner: merman::Renderer,
    theme: DiagramTheme,
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            inner: merman::Renderer::new()
                .with_runtime_policy(RuntimePolicy::try_native().map_err(render_error)?)
                .with_parse_options(ParseOptions::strict()),
            theme: theme::rose_pine_dawn().map_err(render_error)?,
        })
    }

    /// Share one resvg-compatible document pipeline across exports and terminal previews.
    fn document(&self, source: &str, id: String) -> Result<merman::RenderedDocument, String> {
        let mut svg = SvgRequest {
            pipeline: Some(SvgPipeline::resvg_safe()),
            ..Default::default()
        };
        svg.options.diagram_id = Some(id);
        let request = RenderRequest::document(strip_bom(source), OperationControl::new(), svg)
            .with_theme(self.theme.clone());
        match self.inner.render(request).map_err(render_error)? {
            RenderOutput::Document(Some(doc)) => Ok(doc),
            RenderOutput::Document(None) => {
                Err("render failed: no Mermaid diagram detected".into())
            }
            _ => Err("render failed: unexpected Merman output".into()),
        }
    }

    pub fn svg(&self, source: &str) -> Result<String, String> {
        Ok(self
            .document(source, next_svg_diagram_id())?
            .svg()
            .to_owned())
    }

    /// Fit even small diagrams to the padded viewport; zoom may overflow it for panning.
    pub fn png(&self, source: &str, width: u32, height: u32, zoom: f32) -> Result<Vec<u8>, String> {
        let doc = self.document(source, PREVIEW_DIAGRAM_ID.into())?;
        let plan = svg_raster_plan(doc.sealed_svg(), &raster_options()).map_err(render_error)?;
        // Use requested geometry, not the potentially allocation-limited output dimensions.
        let options = raster_options().with_scale(preview_scale(
            plan.requested_width_px,
            plan.requested_height_px,
            width,
            height,
            zoom,
        ));
        doc.export_png(&options, OperationControl::new())
            .map(|out| out.into_bytes())
            .map_err(render_error)
    }

    pub fn raster(&self, source: &str, format: RasterFormat) -> Result<Vec<u8>, String> {
        self.raster_with_scale(source, format, 1.0)
    }

    pub fn raster_with_scale(
        &self,
        source: &str,
        format: RasterFormat,
        scale: f32,
    ) -> Result<Vec<u8>, String> {
        let doc = self.document(source, PREVIEW_DIAGRAM_ID.into())?;
        let options = raster_options().with_scale(scale);
        let control = OperationControl::new();
        match format {
            RasterFormat::Png => doc
                .export_png(&options, control)
                .map(|out| out.into_bytes()),
            RasterFormat::Jpeg => doc
                .export_jpeg(&options, control)
                .map(|out| out.into_bytes()),
            RasterFormat::Pdf => doc
                .export_pdf(&Default::default(), control)
                .map(|out| out.into_bytes()),
        }
        .map_err(render_error)
    }
}

fn render_error(error: impl std::fmt::Display) -> String {
    format!("render failed: {error}")
}

/// The scale that fills a padded preview viewport while preserving the diagram's aspect ratio.
fn preview_scale(
    diagram_width: f64,
    diagram_height: f64,
    viewport_width: u32,
    viewport_height: u32,
    zoom: f32,
) -> f32 {
    let (fit_width, fit_height) = preview_fit_box(viewport_width, viewport_height);
    let fit = ((f64::from(fit_width) / diagram_width.max(1.0))
        .min(f64::from(fit_height) / diagram_height.max(1.0))) as f32;
    // Rounding a scale up can turn an exact fit into a one-pixel overflow.
    fit.next_down() * zoom.max(1.0)
}

/// The padded rectangle that a default preview is allowed to occupy.
///
/// A tiny terminal may not have room for the full margin, but raster dimensions must always stay
/// positive for the renderer.
fn preview_fit_box(width: u32, height: u32) -> (u32, u32) {
    let inset = PREVIEW_EDGE_PADDING * 2;
    (
        width.saturating_sub(inset).max(1),
        height.saturating_sub(inset).max(1),
    )
}

fn next_svg_diagram_id() -> String {
    let nonce = *SVG_PROCESS_NONCE.get_or_init(entropy_nonce);
    next_svg_diagram_id_with(nonce, &SVG_ID_SEQUENCE)
}

fn next_svg_diagram_id_with(nonce: u64, sequence: &AtomicU64) -> String {
    svg_diagram_id(nonce, sequence.fetch_add(1, Ordering::Relaxed))
}

fn svg_diagram_id(nonce: u64, sequence: u64) -> String {
    format!("gph-svg-{nonce:016x}-{sequence}")
}

fn entropy_nonce() -> u64 {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(std::process::id().into());
    hasher.finish()
}

fn strip_bom(source: &str) -> &str {
    source.strip_prefix('\u{feff}').unwrap_or(source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    const FLOWCHART: &str = "flowchart TD\n  A[Start] --> B[Done]\n";

    #[test]
    fn renders_svg() {
        let svg = Renderer::new().unwrap().svg(FLOWCHART).unwrap();
        assert!(svg.starts_with("<svg"), "{svg}");
        assert!(svg.contains("Start"));
    }

    #[test]
    fn svg_ids_are_unique_for_distinct_process_nonces_and_prefix_definitions() {
        let first = svg_diagram_id(0x1234_5678_90ab_cdef, 0);
        let second = svg_diagram_id(0xfedc_ba09_8765_4321, 0);

        assert_ne!(first, second);
        assert_ne!(
            format!("{first}-drop-shadow"),
            format!("{second}-drop-shadow")
        );
        assert_ne!(
            format!("{first}_flowchart-v2-pointEnd"),
            format!("{second}_flowchart-v2-pointEnd")
        );
    }

    #[test]
    fn svg_ids_are_unique_within_a_process() {
        let sequence = AtomicU64::new(0);
        assert_ne!(
            next_svg_diagram_id_with(0x1234_5678_90ab_cdef, &sequence),
            next_svg_diagram_id_with(0x1234_5678_90ab_cdef, &sequence)
        );
    }

    #[test]
    fn svg_exports_have_unique_prefixed_definition_ids() {
        let renderer = Renderer::new().unwrap();
        let first = renderer.svg(FLOWCHART).unwrap();
        let second = renderer.svg(FLOWCHART).unwrap();
        let first_id = root_id(&first);
        let second_id = root_id(&second);

        assert_ne!(first_id, second_id);
        for (svg, id) in [(&first, first_id), (&second, second_id)] {
            // Definition spelling is Merman's; every local paint/marker URL must resolve
            // inside its own diagram's namespace even when two exports share a page.
            let mut marker = false;
            for reference in svg.split("url(#").skip(1) {
                let target = reference.split_once(')').unwrap().0;
                assert!(target.starts_with(id), "{target}");
                assert!(svg.contains(&format!("id=\"{target}\"")), "{target}");
                marker |= target.contains("pointEnd");
            }
            assert!(marker);
        }
    }

    fn root_id(svg: &str) -> &str {
        let prefix = "<svg id=\"";
        let start = svg.find(prefix).expect("SVG root ID") + prefix.len();
        let end = svg[start..].find('\"').expect("end of SVG root ID") + start;
        &svg[start..end]
    }

    #[test]
    fn preview_fit_box_leaves_a_comfortable_margin() {
        assert_eq!(preview_fit_box(640, 480), (610, 450));
        // Keep preview rendering valid even in an unusually small terminal.
        assert_eq!(preview_fit_box(20, 20), (1, 1));
    }

    #[test]
    fn preview_scale_fills_the_padded_viewport_at_default_zoom() {
        let scale = preview_scale(100.0, 200.0, 640, 480, 1.0);
        assert!(scale > 2.24 && scale < 2.25);
        // The default fit enlarges small diagrams, while an explicit zoom still compounds it.
        assert!(scale > 1.0);
        assert!((preview_scale(100.0, 200.0, 640, 480, 1.25) - scale * 1.25).abs() < f32::EPSILON);
    }

    #[test]
    fn renders_png_for_preview() {
        let png = Renderer::new()
            .unwrap()
            .png(FLOWCHART, 640, 480, 1.0)
            .unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let decoder = png::Decoder::new(std::io::Cursor::new(&png));
        let reader = decoder.read_info().unwrap();
        // The small diagram is enlarged until its height reaches the padded boundary.
        assert_eq!(reader.info().height, 450, "{:#?}", reader.info());
    }

    #[test]
    fn svg_uses_rose_pine_dawn_roles_with_a_transparent_background() {
        let svg = Renderer::new().unwrap().svg(FLOWCHART).unwrap();
        let root = svg.split_once('>').expect("SVG root").0;
        assert!(root.starts_with("<svg "), "{root}");
        assert!(root.contains("style=\""), "{root}");
        assert!(root.contains("background-color:transparent"), "{root}");
        assert!(svg.contains("#575279"), "{svg}");
        assert!(svg.contains("#286983"), "{svg}");
    }

    #[test]
    fn sequence_and_pie_use_dawn_roles() {
        let renderer = Renderer::new().unwrap();
        let seq = renderer
            .svg("sequenceDiagram\n A->>+B: Hello\n Note over A,B: Dawn\n B-->>-A: Bye")
            .unwrap();
        assert!(seq.contains(".actor{stroke:#cecacd;fill:#f2e9e1"));
        assert!(seq.contains(".note{stroke:#ea9d34;fill:#f4ede8"));
        let pie = renderer
            .svg("pie\n \"a\" : 1\n \"b\" : 2\n \"c\" : 3\n \"d\" : 4\n \"e\" : 5\n \"f\" : 6")
            .unwrap();
        for color in [
            "#286983", "#56949f", "#ea9d34", "#907aa9", "#d7827e", "#b4637a",
        ] {
            assert!(
                pie.contains(&format!("fill=\"{color}\"")),
                "missing sector {color}"
            );
        }
    }

    #[test]
    fn gantt_tasks_keep_dawn_status_colors() {
        let source = "gantt\n dateFormat YYYY-MM-DD\n section Work\n Active :active, a, 2026-11-20, 1d\n Done :done, b, 2026-11-21, 1d\n Critical :crit, c, 2026-11-22, 1d";
        let svg = Renderer::new().unwrap().svg(source).unwrap();
        assert!(svg.contains("fill:#f4ede8;stroke:#286983"));
        assert!(svg.contains("fill:#56949f;stroke:#56949f"));
        assert!(svg.contains("fill:#b4637a;stroke:#b4637a"));
        assert!(svg.contains(".today{fill:none;stroke:#ea9d34"));
    }

    #[test]
    fn limits_requested_raster_size_before_encoding() {
        let doc = Renderer::new()
            .unwrap()
            .document(FLOWCHART, PREVIEW_DIAGRAM_ID.into())
            .unwrap();
        let plan = svg_raster_plan(doc.sealed_svg(), &raster_options().with_scale(100.0)).unwrap();
        assert!(plan.limited);
        assert!(plan.requested_width_px > f64::from(MAX_SIDE));
        assert_eq!(plan.width_px.max(plan.height_px), MAX_SIDE);
        assert!(u64::from(plan.width_px) * u64::from(plan.height_px) <= u64::from(MAX_SIDE).pow(2));
    }

    #[test]
    fn file_raster_scale_changes_png_dimensions() {
        let renderer = Renderer::new().unwrap();
        let one = renderer
            .raster_with_scale(FLOWCHART, RasterFormat::Png, 1.0)
            .unwrap();
        let three = renderer
            .raster_with_scale(FLOWCHART, RasterFormat::Png, 3.0)
            .unwrap();
        let dimensions = |png: &[u8]| {
            (
                u32::from_be_bytes(png[16..20].try_into().unwrap()),
                u32::from_be_bytes(png[20..24].try_into().unwrap()),
            )
        };
        let (one_width, one_height) = dimensions(&one);
        let (three_width, three_height) = dimensions(&three);
        assert_eq!(three_width, one_width * 3);
        assert_eq!(three_height, one_height * 3);
    }

    #[test]
    fn preview_and_export_png_keep_a_transparent_background() {
        let renderer = Renderer::new().unwrap();
        let preview = renderer.png(FLOWCHART, 640, 480, 1.0).unwrap();
        let exported = renderer.raster(FLOWCHART, RasterFormat::Png).unwrap();

        for png in [&preview, &exported] {
            let decoder = png::Decoder::new(std::io::Cursor::new(png));
            let mut reader = decoder.read_info().unwrap();
            let mut buf = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut buf).unwrap();
            assert_eq!(info.color_type, png::ColorType::Rgba);
            assert_eq!(buf[3], 0, "expected a transparent corner");
            // Flowchart labels, unlike bodies, borders and edges, use Dawn's text ink.
            assert!(
                buf[..info.buffer_size()]
                    .as_chunks::<4>()
                    .0
                    .contains(&[0x57, 0x52, 0x79, 255]),
                "expected visible native label ink"
            );
        }
    }

    #[test]
    fn preview_fits_natural_geometry_larger_than_the_allocation_limit() {
        let nodes = (0..64).map(|n| format!("n{n}")).collect::<Vec<_>>();
        let source = format!("flowchart LR\n{}\n", nodes.join(" --> "));
        let renderer = Renderer::new().unwrap();
        let doc = renderer
            .document(&source, PREVIEW_DIAGRAM_ID.into())
            .unwrap();
        let plan = svg_raster_plan(doc.sealed_svg(), &raster_options()).unwrap();
        assert!(plan.requested_width_px > f64::from(MAX_SIDE));
        let png = renderer.png(&source, 640, 480, 1.0).unwrap();
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 610);
    }

    #[test]
    fn zoom_enlarges_the_rendered_png() {
        let renderer = Renderer::new().unwrap();
        let fit = renderer.png(FLOWCHART, 640, 480, 1.0).unwrap();
        let zoomed = renderer.png(FLOWCHART, 640, 480, 2.0).unwrap();
        let dims = |png: &[u8]| {
            (
                u32::from_be_bytes(png[16..20].try_into().unwrap()),
                u32::from_be_bytes(png[20..24].try_into().unwrap()),
            )
        };
        let (fit_width, fit_height) = dims(&fit);
        let (zoomed_width, zoomed_height) = dims(&zoomed);
        assert!(zoomed_width > fit_width, "{zoomed_width} vs {fit_width}");
        assert!(
            zoomed_height > fit_height,
            "{zoomed_height} vs {fit_height}"
        );
    }

    #[test]
    fn renders_bom_prefixed_svg() {
        let svg = Renderer::new()
            .unwrap()
            .svg(&format!("\u{feff}{FLOWCHART}"))
            .unwrap();
        assert!(svg.starts_with("<svg"), "{svg}");
    }

    #[test]
    fn renders_bom_prefixed_png() {
        let png = Renderer::new()
            .unwrap()
            .png(&format!("\u{feff}{FLOWCHART}"), 640, 480, 1.0)
            .unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn rejects_non_diagrams() {
        assert!(Renderer::new().unwrap().svg("not Mermaid").is_err());
    }
}
