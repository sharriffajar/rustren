//! Pure-Rust zero-dependency exporters & importers for Clipen:
//! SVGOMG-class SVG + pure-Rust SVG importer, native Adobe Illustrator `.ai` (modern PDF-AI &
//! classic AI8 + `.ai` importer), native vector PDF 1.7 with vector shadings, CAD DXF R2000,
//! Forma 2D profile scripts, and JSON manifest.

pub mod ai;
#[cfg(feature = "exporters")]
pub mod dxf;
#[cfg(feature = "exporters")]
pub mod forma;
pub mod inflate;
#[cfg(feature = "exporters")]
pub mod json;
#[cfg(feature = "exporters")]
pub mod pdf;
#[cfg(feature = "exporters")]
pub mod pdf_shading;
#[cfg(feature = "exporters")]
pub mod svg;
pub mod svg_import;
pub mod trace;

#[cfg(feature = "exporters")]
pub use ai::{export_ai, export_ai8, AiOptions};
pub use ai::{import_ai, AiImportError};
#[cfg(feature = "exporters")]
pub use dxf::{export_dxf, DxfCurveMode, DxfOptions};
#[cfg(feature = "exporters")]
pub use forma::{export_forma_script, FormaOptions};
#[cfg(feature = "exporters")]
pub use json::{escape_json_str, export_manifest_json};
#[cfg(feature = "exporters")]
pub use pdf::{export_pdf, PdfOptions};
#[cfg(feature = "exporters")]
pub use svg::{export_svg, SvgOptions};
pub use svg_import::{import_svg, SvgImportError};
pub use trace::{decode_png, trace_png, DecodedPng, TraceError, TraceOptions};
