use clipen_export::{export_svg, SvgOptions};
use clipen_geom::Vec2;
use clipen_scene::{Color, Document, Paint, Shape, StrokeStyle};
use clipen_text::{text_outlines, text_strokes, TextAlign};

#[test]
fn clipen_text_svg_emits_explicit_fill_none_for_stroke_font_and_no_black_stroke_for_fill() {
    let mut doc = Document::default();

    let mut stroked = Shape::new(
        "stroke_text",
        text_strokes("SLOT 0", Vec2::new(10.0, 40.0), 20.0, 0.0, TextAlign::Left),
    );
    stroked.fill = Paint::None;
    stroked.stroke = Some(StrokeStyle {
        paint: Paint::Solid(Color::WHITE),
        width: 1.0,
        ..StrokeStyle::default()
    });
    doc.shapes.push(stroked);

    let mut filled = Shape::new(
        "filled_text",
        text_outlines(
            "SLOT 0",
            Vec2::new(10.0, 80.0),
            20.0,
            0.0,
            1.3,
            TextAlign::Left,
        ),
    );
    filled.fill = Paint::Solid(Color::WHITE);
    filled.stroke = None;
    doc.shapes.push(filled);

    let svg = export_svg(&doc, SvgOptions::default());
    let stroke_line = svg
        .lines()
        .find(|l| l.contains("stroke_text"))
        .unwrap_or(&svg);
    let fill_line = svg
        .lines()
        .find(|l| l.contains("filled_text"))
        .unwrap_or(&svg);
    assert!(
        stroke_line.contains("fill=\"none\""),
        "stroke text must explicitly set fill=none: {stroke_line}"
    );
    assert!(
        stroke_line.contains("#ffffff"),
        "stroke text keeps its stroke color: {stroke_line}"
    );
    assert!(
        fill_line.contains("stroke=\"none\""),
        "filled text must not emit a black stroke: {fill_line}"
    );
    assert!(
        !fill_line.contains("#000000"),
        "filled text must not reference black: {fill_line}"
    );
}
