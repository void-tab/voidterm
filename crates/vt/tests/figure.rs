//! The screen as an SVG figure.
//!
//! libghostty-vt is native code, so these tests are skipped under Miri.
#![cfg(not(miri))]

use vt::{FigureStyle, Rgb, capture, figure};

/// A colour as the `#rrggbb` the SVG attributes take.
fn hex(color: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// The root element of the document.
fn root(svg: &str) -> String {
    let end = svg.find('>').expect("a root element");
    svg[..end].to_string()
}

/// The `<text>` element of every row.
fn rows(svg: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<text ") {
        let after = &rest[start..];
        let end = after.find("</text>").expect("a closed text element");
        out.push(after[..end + "</text>".len()].to_string());
        rest = &after[end + "</text>".len()..];
    }
    out
}

/// The runs of a text element: the attributes of the run, and the text it carries.
fn runs(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("<tspan") {
        let after = &rest[start..];
        let open = after.find('>').expect("a closed tspan");
        let close = after.find("</tspan>").expect("a closed tspan");
        out.push((
            after[..open].to_string(),
            after[open + 1..close].to_string(),
        ));
        rest = &after[close + "</tspan>".len()..];
    }
    out
}

/// The text of a row, whatever runs it is made of.
fn row_text(text: &str) -> String {
    runs(text).into_iter().map(|(_, body)| body).collect()
}

/// The run of a row that carries `needle`.
fn run_with(text: &str, needle: char) -> (String, String) {
    runs(text)
        .into_iter()
        .find(|(_, body)| body.contains(needle))
        .unwrap_or_else(|| panic!("no run carries {needle:?} in {text:?}"))
}

/// The figure of a replay, in the default style.
fn figure_of(replay: &vt::Replay) -> String {
    figure::svg(&replay.grid, &FigureStyle::default())
}

#[test]
fn the_figure_is_an_svg_document() {
    let replay = capture::replay(b"hello\r\n", 80, 24).expect("replay");
    let svg = figure_of(&replay);

    assert!(svg.starts_with("<svg"), "{:?}", svg);
    assert!(svg.ends_with("</svg>"), "{:?}", svg);
    assert!(
        svg.contains("xmlns=\"http://www.w3.org/2000/svg\""),
        "{:?}",
        svg
    );
    assert!(root(&svg).contains("viewBox="), "{:?}", root(&svg));
}

#[test]
fn a_row_carries_the_text_of_the_screen() {
    let replay = capture::replay(b"hello\r\n", 80, 24).expect("replay");
    let svg = figure_of(&replay);

    assert!(svg.contains("hello"), "{:?}", svg);
    let first = rows(&svg).into_iter().next().expect("a first row");
    assert!(row_text(&first).starts_with("hello"), "{:?}", first);
    // Every row of the screen is a text element of its own.
    assert_eq!(rows(&svg).len(), replay.rows as usize);
}

#[test]
fn a_foreground_colour_lands_on_its_run() {
    let replay = capture::replay(b"\x1b[31mred\x1b[0m", 80, 24).expect("replay");
    let color = replay.grid.cells[0].fg.expect("a foreground colour");

    let svg = figure_of(&replay);
    let first = rows(&svg).into_iter().next().expect("a first row");
    let (attributes, _) = run_with(&first, 'r');

    assert!(
        attributes.contains(&format!("fill=\"{}\"", hex(color))),
        "{attributes:?} for {color:?}"
    );
    // The colour of the cell is the red of the palette.
    assert!(color.r > color.g && color.r > color.b, "{color:?}");
}

#[test]
fn a_background_colour_gets_a_rect_behind_the_text() {
    let replay = capture::replay(b"\x1b[41mX\x1b[0m", 80, 24).expect("replay");
    let color = replay.grid.cells[0].bg.expect("a background colour");

    let svg = figure_of(&replay);
    let rects: Vec<&str> = svg.lines().filter(|line| line.contains("<rect ")).collect();
    let background = rects
        .iter()
        .find(|rect| rect.contains(&format!("fill=\"{}\"", hex(color))))
        .unwrap_or_else(|| panic!("no rect for {color:?} in {rects:?}"));

    assert!(background.contains("x=\"0\""), "{background:?}");
    assert!(background.contains("y=\"0\""), "{background:?}");
    // The ground of the figure is a rect of its own, in the default background.
    assert_eq!(rects.len(), 2, "{rects:?}");
    // The background is painted before the text, so the text is on top of it.
    let rect_line = svg.lines().position(|line| line == *background);
    let text_line = svg.lines().position(|line| line.contains("<text "));
    assert!(rect_line < text_line, "{rect_line:?} before {text_line:?}");
}

#[test]
fn the_characters_xml_cannot_carry_are_escaped() {
    let replay = capture::replay(b"<a> & \"q\" 'z'", 80, 24).expect("replay");
    let svg = figure_of(&replay);

    assert!(svg.contains("&lt;a&gt;"), "{:?}", svg);
    assert!(svg.contains("&amp;"), "{:?}", svg);
    assert!(svg.contains("&quot;"), "{:?}", svg);
    assert!(svg.contains("&#39;"), "{:?}", svg);

    for row in rows(&svg) {
        for (_, body) in runs(&row) {
            assert!(!body.contains('<'), "{body:?}");
            assert!(!body.contains('>'), "{body:?}");
            assert!(!body.contains('"'), "{body:?}");
            // Every ampersand of the text opens an entity, so none is left over.
            let bare = body
                .replace("&amp;", "")
                .replace("&lt;", "")
                .replace("&gt;", "")
                .replace("&quot;", "")
                .replace("&#39;", "");
            assert!(!bare.contains('&'), "{body:?}");
        }
    }
}

#[test]
fn the_same_screen_gives_the_same_figure() {
    let replay = capture::replay(b"\x1b[31mred\x1b[0m hello", 80, 24).expect("replay");
    let style = FigureStyle::default();

    let first = figure::svg(&replay.grid, &style);
    let second = figure::svg(&replay.grid, &style);

    assert_eq!(first, second);
}

#[test]
fn the_figure_is_the_size_of_the_grid() {
    let style = FigureStyle::default();
    let replay = capture::replay(b"hello", 10, 4).expect("replay");

    let svg = figure::svg(&replay.grid, &style);
    let width = replay.cols as f32 * style.cell_width;
    let height = replay.rows as f32 * style.cell_height;

    assert_eq!(width, 80.0);
    assert_eq!(height, 64.0);
    let root = root(&svg);
    assert!(root.contains(&format!("width=\"{width}\"")), "{root:?}");
    assert!(root.contains(&format!("height=\"{height}\"")), "{root:?}");
    assert!(
        root.contains(&format!("viewBox=\"0 0 {width} {height}\"")),
        "{root:?}"
    );
}

#[test]
fn the_attributes_of_a_cell_land_on_its_run() {
    let replay =
        capture::replay(b"\x1b[1mB\x1b[0m\x1b[3mI\x1b[0m\x1b[4mU\x1b[0m", 80, 24).expect("replay");
    let svg = figure_of(&replay);
    let first = rows(&svg).into_iter().next().expect("a first row");

    let (bold, _) = run_with(&first, 'B');
    assert!(bold.contains("font-weight=\"bold\""), "{bold:?}");
    let (italic, _) = run_with(&first, 'I');
    assert!(italic.contains("font-style=\"italic\""), "{italic:?}");
    let (underline, _) = run_with(&first, 'U');
    assert!(
        underline.contains("text-decoration=\"underline\""),
        "{underline:?}"
    );
}
